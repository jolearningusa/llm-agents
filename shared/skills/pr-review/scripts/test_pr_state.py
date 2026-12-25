"""Tests for pr_state.py (spec: docs/specs/pr-watch-review.md, PW-1..PW-6, PW-8).

Run: python3 -m unittest discover -s shared/skills/pr-review/scripts -p 'test_*.py'
"""
import unittest

import pr_state as s

H1, H2 = 'a' * 40, 'b' * 40


def pull(n=1, author='alice', head=H1, draft=False, labels=(), users=(), teams=()):
    return {'number': n, 'title': f'PR {n}', 'html_url': f'https://x/{n}',
            'user': {'login': author}, 'draft': draft, 'head': {'sha': head},
            'base': {'ref': 'main'}, 'labels': [{'name': x} for x in labels],
            'requested_reviewers': [{'login': u} for u in users],
            'requested_teams': [{'slug': t} for t in teams]}


def review(head, verdict='needs-update', last=2, who='owner', at='2026-12-20T00:00:00Z'):
    return {'id': 1, 'user': {'login': who}, 'submitted_at': at, 'html_url': 'u',
            'body': 'text\n' + s.marker(head, 'full', last, verdict)}


def classify(p, items=(), compare='ahead', **opts):
    def cmp(old, new):
        if compare == 'error':
            raise RuntimeError('gone')
        return compare
    return s.classify(p, list(items), 'owner', opts, ['core'], cmp)


class Filters(unittest.TestCase):
    def test_own_pr_skipped_unless_included(self):  # PW-1
        self.assertEqual(classify(pull(author='Owner'))['reason'],
                         'authored by owner, review not asked')
        self.assertEqual(classify(pull(author='owner'), include_own=True)['mode'], 'full')

    def test_own_pr_reviewed_when_asked_by_label(self):  # PW-8
        ask = 'pr-review: requested'

        def own(items=(), labels=(ask,), **kw):
            opts = {k: kw.pop(k) for k in ('only_requested', 'skip_labels') if k in kw}
            return classify(pull(author='Owner', labels=labels, **kw), items,
                            ask_labels=[ask], **opts)
        self.assertEqual(own()['mode'], 'full')
        self.assertEqual(own(labels=['other'])['reason'], 'authored by owner, review not asked')
        # The owner cannot be a requested reviewer on their own PR: the label is the request.
        self.assertEqual(own(only_requested=True)['mode'], 'full')
        # The label stays on: unchanged heads are skipped, new commits get a delta.
        self.assertEqual(own([review(H1)])['reason'], 'no new commits since last review')
        self.assertEqual(own([review(H1)], head=H2)['mode'], 'delta')
        # Other filters still apply.
        self.assertEqual(own(draft=True)['reason'], 'draft')
        self.assertEqual(own(labels=[ask, 'no'], skip_labels=['no'])['reason'], 'skip label: no')
        # On someone else's PR the label does not replace a review request.
        e = classify(pull(labels=[ask]), ask_labels=[ask], only_requested=True)
        self.assertEqual(e['reason'], 'owner not a requested reviewer')

    def test_only_requested(self):  # PW-2
        self.assertEqual(classify(pull(), only_requested=True)['mode'], 'skip')
        self.assertEqual(classify(pull(users=['owner']), only_requested=True)['mode'], 'full')
        self.assertEqual(classify(pull(teams=['core']), only_requested=True)['mode'], 'full')
        # GitHub drops the reviewer from the request list after a review: keep following it.
        e = classify(pull(head=H2), [review(H1)], only_requested=True)
        self.assertEqual(e['mode'], 'delta')

    def test_drafts_bots_skip_label(self):  # PW-6
        self.assertEqual(classify(pull(draft=True))['reason'], 'draft')
        self.assertEqual(classify(pull(draft=True), include_drafts=True)['mode'], 'full')
        self.assertEqual(classify(pull(author='dependabot[bot]'))['reason'], 'authored by a bot')
        e = classify(pull(labels=['pr-review: skip']), skip_labels=['pr-review: skip'])
        self.assertEqual(e['mode'], 'skip')


class Modes(unittest.TestCase):
    def test_unchanged_head_skipped(self):  # PW-3
        e = classify(pull(head=H1), [review(H1, 'ready-to-merge')])
        self.assertEqual((e['mode'], e['reason']), ('skip', 'no new commits since last review'))

    def test_wait_ci_rechecks(self):  # PW-3
        self.assertEqual(classify(pull(head=H1), [review(H1, 'wait-ci')])['mode'], 'recheck')

    def test_delta_and_rereview(self):  # PW-4
        e = classify(pull(head=H2), [review(H1, last=4)])
        self.assertEqual((e['mode'], e['since'], e['next_finding']), ('delta', H1, 5))
        self.assertEqual(classify(pull(head=H2), [review(H1)], compare='diverged')['mode'], 'rereview')
        self.assertEqual(classify(pull(head=H2), [review(H1)], compare='error')['mode'], 'rereview')

    def test_other_accounts_markers_ignored(self):  # PW-5
        e = classify(pull(head=H1), [review(H1, 'ready-to-merge', who='mallory')])
        self.assertEqual(e['mode'], 'full')
        self.assertEqual(e['prior_reviews'], [])

    def test_latest_marker_wins(self):
        items = [review(H2, 'ready-to-merge', at='2026-12-21'), review(H1, at='2026-12-20')]
        self.assertEqual(classify(pull(head=H2), items)['mode'], 'skip')

    def test_limit(self):  # PW-6
        entries = [{'mode': m} for m in ('full', 'skip', 'delta', 'recheck', 'rereview')]
        modes = [e['mode'] for e in s.apply_limit(entries, 2)]
        self.assertEqual(modes, ['full', 'skip', 'delta', 'recheck', 'over-limit'])


class Marker(unittest.TestCase):
    def test_round_trip_and_validation(self):
        line = s.marker(H1, 'delta', 7, 'wait-ci')
        self.assertEqual(s.MARKER.search(line)['last'], '7')
        for bad in [('x', 'full', 1, 'wait-ci'), (H1, 'skip', 1, 'wait-ci'),
                    (H1, 'full', -1, 'wait-ci'), (H1, 'full', 1, 'approved')]:
            with self.assertRaises(ValueError):
                s.marker(*bad)


class Plan(unittest.TestCase):
    def test_plan_with_fake_github(self):
        pulls = [pull(1, head=H1), pull(3, author='owner'), pull(2, head=H2)]
        data = {'repos/o/r/pulls?state=open': pulls,
                'repos/o/r/pulls/2/reviews': [review(H1)]}

        def fetch(path, pages=False):
            if '/compare/' in path:
                return {'status': 'ahead'}
            return data.get(path, [])
        result = s.plan('o/r', 'owner', {'limit': 8}, fetch)
        self.assertEqual([(e['number'], e['mode']) for e in result],
                         [(3, 'skip'), (2, 'delta'), (1, 'full')])


if __name__ == '__main__':
    unittest.main()
