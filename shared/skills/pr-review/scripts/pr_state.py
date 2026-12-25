#!/usr/bin/env python3
"""Decide which pull requests the pr-watch / pr-review skills act on, and how.

Read-only: it only calls GET endpoints of the GitHub REST API through `gh api`.
Reviews, labels and any other writes are done by the agent following
`shared/skills/pr-review/SKILL.md`. Spec: llm-agents docs/specs/pr-watch-review.md.
"""
import argparse
import json
import re
import subprocess
import sys

MODES = ('full', 'delta', 'rereview', 'recheck')
VERDICTS = ('ready-to-merge', 'needs-update', 'wait-ci')
MARKER = re.compile(
    r'<!-- pr-review:v1 head=(?P<head>[0-9a-f]{40}) mode=(?P<mode>full|delta|rereview|recheck)'
    r' last=PR(?P<last>\d+) verdict=(?P<verdict>ready-to-merge|needs-update|wait-ci) -->')
SHA = re.compile(r'^[0-9a-f]{40}$')
REVIEW_MODES = {'full', 'delta', 'rereview'}


def gh(path, pages=False):
    """GET one REST path. With pages=True, follow page=N until a short page."""
    def call(p):
        out = subprocess.check_output(['gh', 'api', p], text=True, timeout=120,
                                      stdin=subprocess.DEVNULL)
        return json.loads(out)
    if not pages:
        return call(path)
    items, page, sep = [], 1, '&' if '?' in path else '?'
    while True:
        chunk = call(f'{path}{sep}per_page=100&page={page}')
        items += chunk
        if len(chunk) < 100:
            return items
        page += 1


def marker(head, mode, last, verdict):
    if not SHA.match(head) or mode not in MODES or last < 0 or verdict not in VERDICTS:
        raise ValueError('invalid marker fields')
    return f'<!-- pr-review:v1 head={head} mode={mode} last=PR{last} verdict={verdict} -->'


def prior_reviews(items, owner):
    """Markers written by `owner` only, oldest first.

    `items` are PR reviews and issue comments. Anyone can paste a marker, so
    markers from other accounts are ignored; otherwise a third party could make
    the watcher skip their PR.
    """
    found = []
    for item in items:
        if ((item.get('user') or {}).get('login') or '').lower() != owner.lower():
            continue
        match = MARKER.search(item.get('body') or '')
        if match:
            found.append({'id': item.get('id'), 'url': item.get('html_url'),
                          'at': item.get('submitted_at') or item.get('created_at') or '',
                          'head': match['head'], 'mode': match['mode'],
                          'last': int(match['last']), 'verdict': match['verdict']})
    return sorted(found, key=lambda r: (r['at'], r['id'] or 0))


def filter_reason(pull, owner, opts, owner_teams, priors):
    """Return why a PR is filtered out, or None to keep it."""
    author = (pull.get('user') or {}).get('login') or ''
    labels = {label['name'] for label in pull.get('labels') or []}
    own = author.lower() == owner.lower()
    # Agents open PRs under the owner's account, so "own" does not mean the owner
    # wrote it. GitHub also refuses a review request to the author: a label asks.
    asked = own and bool(labels & set(opts.get('ask_labels') or ()))
    if own and not asked and not opts.get('include_own'):
        return 'authored by owner, review not asked'
    if author.endswith('[bot]') and not opts.get('include_bots'):
        return 'authored by a bot'
    if pull.get('draft') and not opts.get('include_drafts'):
        return 'draft'
    skip = set(opts.get('skip_labels') or ())
    if labels & skip:
        return 'skip label: ' + ', '.join(sorted(labels & skip))
    if opts.get('only_requested') and not priors and not asked:
        users = {(u.get('login') or '').lower() for u in pull.get('requested_reviewers') or []}
        teams = {t.get('slug') for t in pull.get('requested_teams') or []}
        if owner.lower() not in users and not teams & set(owner_teams):
            return 'owner not a requested reviewer'
    return None


def decide(head, priors, compare_status):
    """Return mode, reason, the commit a delta starts from, and the next finding number.

    compare_status(old, new) returns the REST compare status of old...new;
    'ahead' means new only adds commits on top of old.
    """
    nxt = max((r['last'] for r in priors), default=0) + 1
    if not priors:
        return {'mode': 'full', 'reason': 'never reviewed', 'since': None, 'next_finding': nxt}
    latest = priors[-1]
    if latest['head'] == head:
        if latest['verdict'] == 'wait-ci':
            return {'mode': 'recheck', 'reason': 'same head, waiting for CI',
                    'since': head, 'next_finding': nxt}
        return {'mode': 'skip', 'reason': 'no new commits since last review',
                'since': head, 'next_finding': nxt}
    try:
        status = compare_status(latest['head'], head)
    except Exception:  # unknown or garbage-collected commit after a force-push
        status = 'unknown'
    if status == 'ahead':
        return {'mode': 'delta', 'reason': 'new commits since last review',
                'since': latest['head'], 'next_finding': nxt}
    return {'mode': 'rereview', 'reason': 'history rewritten since last review',
            'since': latest['head'], 'next_finding': nxt}


def classify(pull, items, owner, opts, owner_teams, compare_status):
    priors = prior_reviews(items, owner)
    entry = {'number': pull['number'], 'title': pull.get('title'), 'url': pull.get('html_url'),
             'author': (pull.get('user') or {}).get('login'), 'draft': bool(pull.get('draft')),
             'head': pull['head']['sha'], 'base_ref': pull['base']['ref'],
             'prior_reviews': priors}
    reason = filter_reason(pull, owner, opts, owner_teams, priors)
    if reason:
        entry.update({'mode': 'skip', 'reason': reason, 'since': None,
                      'next_finding': max((r['last'] for r in priors), default=0) + 1})
    else:
        entry.update(decide(pull['head']['sha'], priors, compare_status))
    return entry


def apply_limit(entries, limit):
    """Keep at most `limit` review modes (newest first); later ones become over-limit."""
    used = 0
    for entry in entries:
        if entry['mode'] in REVIEW_MODES:
            used += 1
            if used > limit:
                entry['mode'], entry['reason'] = 'over-limit', f'more than {limit} PRs this run'
    return entries


def plan(repo, owner, opts, fetch=gh):
    pulls = fetch(f'repos/{repo}/pulls?state=open', True)
    if opts.get('numbers'):
        pulls = [p for p in pulls if p['number'] in set(opts['numbers'])]
    pulls.sort(key=lambda p: p['number'], reverse=True)
    owner_teams = []
    if opts.get('only_requested'):
        try:
            owner_teams = [t['slug'] for t in fetch('user/teams', True)]
        except Exception:  # token without read:org: match the owner only
            owner_teams = []

    def compare_status(old, new):
        return fetch(f'repos/{repo}/compare/{old}...{new}')['status']

    entries = []
    for pull in pulls:
        n = pull['number']
        items = fetch(f'repos/{repo}/pulls/{n}/reviews', True)
        items += fetch(f'repos/{repo}/issues/{n}/comments', True)
        entries.append(classify(pull, items, owner, opts, owner_teams, compare_status))
    return apply_limit(entries, opts.get('limit', 8))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    p = sub.add_parser('plan', help='print the review plan as JSON')
    p.add_argument('--repo', required=True, help='owner/name')
    p.add_argument('--owner', help='whose review queue; default: gh api user')
    p.add_argument('--include-own', action='store_true')
    p.add_argument('--only-requested', action='store_true')
    p.add_argument('--include-drafts', action='store_true')
    p.add_argument('--include-bots', action='store_true')
    p.add_argument('--skip-label', action='append', default=None)
    p.add_argument('--ask-label', action='append', default=None,
                   help="label that asks for a review of the owner's own PR")
    p.add_argument('--limit', type=int, default=8)
    p.add_argument('--pr', type=int, action='append', dest='numbers')
    m = sub.add_parser('marker', help='print the hidden state marker')
    m.add_argument('--head', required=True)
    m.add_argument('--mode', required=True)
    m.add_argument('--last', type=int, required=True)
    m.add_argument('--verdict', required=True)
    args = parser.parse_args(argv)
    if args.command == 'marker':
        try:
            print(marker(args.head, args.mode, args.last, args.verdict))
        except ValueError as error:
            print(error, file=sys.stderr)
            return 1
        return 0
    opts = {'include_own': args.include_own, 'only_requested': args.only_requested,
            'include_drafts': args.include_drafts, 'include_bots': args.include_bots,
            'skip_labels': args.skip_label or ['pr-review: skip'],
            'ask_labels': args.ask_label or ['pr-review: requested'],
            'limit': args.limit, 'numbers': args.numbers}
    owner = args.owner or gh('user')['login']
    print(json.dumps(plan(args.repo, owner, opts), ensure_ascii=False, indent=2))
    return 0


if __name__ == '__main__':
    sys.exit(main())
