# GitHub App connector (DSH harness plugin)

Status: Draft · Owner: agent (thread "Plan running coding jobs in agent-os") ·
Date: 2026-12-20 · Related: agent-os
[`docs/dsh_specs/dsh-coding-workspace.md`](https://github.com/jolearningusa/agent-os/blob/main/docs/dsh_specs/dsh-coding-workspace.md)
(CW4), [`harness-index.md`](harness-index.md) (how harness plugins are listed).

## Purpose

DeepSeek Harness (DSH) agents can already read and write code, but they reach
GitHub only through a `gh` that someone signed in by hand
(`gh auth login`) or a personal token. Neither fits a server where many
people's agents run, and neither gives short-lived, per-repository access.

This harness plugin connects one or more **GitHub Apps** to DSH. Once
connected, the agent uses plain `git` and `gh` (clone, push, open and review
pull requests) and DSH's own pull request panel works, with:

- tokens that live for at most one hour (eight for user tokens) and are scoped
  to one repository and a fixed permission set;
- no token in any file, config row or environment the agent can list;
- the connection shown on DSH's Plugins page like DSH's other connectors.

It is written as a general DSH plugin, not an Agent OS one, so it can be
published for anyone who runs DSH. Agent OS uses it in its `user` mode (see
[Token sources](#token-sources)): a person connects their own GitHub account
on the DSH Plugins page. `app` and `broker` stay available modes.

**Decision (user, 2026-12-20, later the same day):** Agent OS's user-facing
GitHub path is personal connect (GA4 `user` mode, device flow). An earlier
same-day decision that Agent OS would use `broker` and open PRs as
`<app>[bot]` is superseded. People still must not paste long-lived tokens
into files.

## What DSH already has, and what is missing

Checked against our pinned DSH (`dsh-v0.3.0-rc.4`, commit `22a53e1`).

| DSH piece | What it gives | Used here |
|---|---|---|
| `connector/*` (Feishu, DingTalk, WeCom, Linear, Notion, Tencent Docs/Meeting) | The "connector plugin" pattern: one package per outside service, account shown on the Plugins page | Same pattern. **There is no GitHub connector** |
| `ctx.connectorAccounts` (`dsh-client-ui-connector-account`) | Plugins page section, status, buttons (check, connect, cancel), activation prompt; no browser code needed | Yes: one account per connection |
| `ctx.credentials` (`dsh-credentials`) | Secret references by name, and per-plugin credential records | Yes: private key reference, user grants |
| `ctx.authorization` (`dsh-authorization`) | Human sign-in flows (show a URL and a code, wait) | Yes: GitHub device flow for user mode |
| `ctx.systemPrompt` | Runtime context for the model | Yes: tells the model it is connected and how |
| `ctx.shellEnv` (`dsh-shell-env`) | Extra `DSH_*` variables in every model shell call (only `DSH_*` names) | Yes: socket path |
| `dsh-experimental-forge-github` | Pull request panel and polling through the `gh` CLI. It **removes every variable whose name contains `TOKEN`, `KEY`, `SECRET` or `PASSWORD`** from `gh`'s environment and relies on `gh`'s own credential store. Its `ghCommand` option replaces the `gh` it runs | Yes: `ghCommand` points to our wrapper, which fetches a token itself |
| `ctx.mcpManager` with OAuth | Hosted MCP servers (how Linear and Notion connect) | Optional, later (GA6): GitHub's own MCP server for API tools, fed by this plugin's tokens. See [Connectors tab, MCP and this plugin](#connectors-tab-mcp-and-this-plugin) |
| `dsh-client-ui-connectors` (Plugins → **Connectors** tab, experimental) | "Official connectors" list + **Add MCP server** / **Import MCP servers** for custom MCP rows | Not by itself: its official list is a fixed list of DSH package names in `src/client/connectors.ts` |

So DSH has the framework for connectors but nothing that turns a GitHub App
into credentials for `git` and `gh`. This plugin is that missing piece.

### Connectors tab, MCP and this plugin

In DSH a **connector is a plugin bundle**, not an MCP server. Some
connectors register a hosted MCP server (Linear, Notion, Tencent Docs); others
install a vendor CLI and keep its account (Feishu, WeCom, DingTalk). The
Connectors tab shows both kinds as "Official connectors" (a fixed list in
DSH's code), and under them **custom MCP servers**: plain MCP rows that a
person adds with **Add MCP server** (URL plus no auth, a bearer token or
OAuth) or imports from Codex or Claude Code.

So there are two ways GitHub could enter DSH, and they do different jobs:

| | GitHub's MCP server via **Add MCP server** | This plugin (`gh` + `git` + GitHub App) |
|---|---|---|
| What the model gets | ~100 API tools: issues, PRs, reviews, Actions, code search, file read/write through the API | The real `git` and `gh` in its shell, plus DSH's PR panel |
| Clone, branch, build, test, push the workspace | **No.** MCP has no Git transport; file writes go one file per API call and skip the local build | **Yes**, the normal coding loop |
| DSH PR panel (forge-github) | No, it only talks to `gh` | Yes, via `ghCommand` |
| Auth | One bearer for every repo: a personal token (what we want to avoid) or OAuth with an OAuth/GitHub App that the *MCP host* registers; DSH's MCP OAuth needs a client ID it doesn't have for GitHub | Our own GitHub App: 1 h tokens narrowed to one repo, or the person through device flow |
| Context cost | Every enabled tool's schema in every request | One short runtime-context section |

A coding job needs the right-hand column, so this plugin is the base. GitHub's
MCP server is still useful on top (searching issues, reading Actions logs,
reviewing across repos), and the two fit like this:

- **Now:** a person may add GitHub's MCP server as a custom server with their
  own token. It works side by side; nothing in this plugin depends on it.
- **GA6 (optional):** the plugin registers GitHub's MCP server itself through
  `ctx.mcpManager` (as Linear does), with `toolsets` limited (for example
  `issues,pull_requests,actions`), and answers its `Authorization` header from
  the same connection: the person's token in `user` mode, or an owner-wide
  installation token in `app`/`broker` mode, refreshed before expiry. One
  connection then powers both `git`/`gh` and the MCP tools, and the person
  never pastes a token. Before GA6 we must confirm that the remote server
  accepts GitHub App tokens (`ghs_`, `ghu_`) as bearers, or run the
  open-source `github-mcp-server` locally with the token in its environment.
- **Showing on the Connectors tab:** because "Official connectors" is a fixed
  list, this plugin shows on **Installed** with its own page (account,
  Connect, Set up Git). To list it under Connectors we either add one row to
  that list in our DSH patch set (agent-os `docker/dsh/patches/`), or get it
  accepted upstream (GA5), where it would join the list for everyone.

## Scope and non-goals

In scope:

- Several connections at once (several GitHub Apps, github.com and GitHub
  Enterprise Server hosts), routed by repository owner.
- Three token sources: the plugin signs as the App itself (`app`), as the
  person through the App (`user`), or asks an outside broker (`broker`).
- A git credential helper and a `gh` wrapper, both fed from a socket that only
  the DSH host serves.
- Plugins page account, runtime context, setup of Git's credential helper.
- Publishing: our catalog index first, npm later, and an offer upstream.

Not in scope: GitHub OAuth Apps or personal access tokens (the point is to
avoid them); webhooks (the App needs none); GitHub API tools for the model
(the agent already has `gh`); Windows named pipes (POSIX first); permission
rules about *what* the agent may do with a repo (that is the guard plugin in
agent-os CW3).

## User flow

### Owner: create the GitHub App (once per org)

1. GitHub → org **Settings → Developer settings → GitHub Apps → New GitHub
   App**. Name it (for example "Agent OS"), homepage = your site, **Webhook:
   off**.
2. Repository permissions: **Contents: Read and write**, **Pull requests:
   Read and write**, **Metadata: Read** (mandatory), **Checks: Read**,
   **Actions: Read**, **Commit statuses: Read**, optionally **Issues: Read and
   write** and **Workflows: Read and write** (only if agents may edit
   `.github/workflows`).
3. "Where can this App be installed": only this account.
4. For `user` mode (Agent OS's user-facing path) also tick **Enable Device
   Flow** and **Expire user authorization tokens**. Copy the **Client ID**.
   The person never pastes that client ID or any token into DSH.
5. Create the App, note the **App ID**. For `app` mode, **Generate a private
   key** (`.pem`) and keep it out of every repository. Agent OS `user` mode
   uses the Client ID and device flow; the private key does not enter a
   person's DSH.
6. Make **one App per platform** (for example live, staging, a laptop DSH):
   each has its own key, permissions, installed repositories and bot name, so
   one can be revoked without touching the others. An App can hold several
   private keys, but they share everything else; use that only to rotate.
7. **Install App** on the org and pick the repositories agents may use (or
   all). An App installed by someone else (for example the Claude GitHub App)
   cannot be used: `app` and `broker` mode need our own App's private key, and
   `user` mode needs our own App's Client ID and device flow.

### Person: connect in DSH

1. Install the plugin (Discover, or the `cordis.patch.yml` row) and fill one
   connection (App ID, key reference or client ID, owners). Agent OS renders
   the `user` connection for each person; the person does not edit that row.
2. The Plugins page shows **GitHub App: Agent OS**. In Agent OS `user` mode
   the account starts **Not connected**. **Connect** shows a code and opens
   `https://github.com/login/device`; after the person approves, it shows
   *Connected as <login>*. **Disconnect** ends that grant. In `app` and
   `broker` mode the page shows *Connected as agent-os[bot]* with no Connect
   step.
3. **Set up Git** (one click) adds the credential helper to Git's global
   config. Platforms can preset it in the image instead.
4. In a conversation: `git clone https://github.com/<owner>/<repo>`, commit,
   `git push`, `gh pr create`. Nothing asks for a password; the PR panel shows
   the pull request. In Agent OS those actions run as the connected GitHub
   login. If the account is not connected, Git and `gh` fail closed and the
   helper tells the person to connect on the Plugins page.

## Interfaces

### Package

Folder `catalog/harness-plugins/github-app/` in this repo, npm name
`@jolearningusa/dsh-github-app`, MIT, `engines.dsh >=0.3.0-rc.4`,
`dsh.bundle.patch: ./cordis.patch.yml`. Node built-ins only (`node:crypto`
signs the App JWT with RS256, `fetch` calls GitHub, `node:net` serves the
socket); DSH packages are peer dependencies.

```yaml
# cordis.patch.yml
- insert:
    - id: github-app
      name: '@jolearningusa/dsh-github-app'
```

### Configuration

```yaml
- id: github-app
  name: '@jolearningusa/dsh-github-app'
  config:
    connections:
      - id: agent-os                 # [a-z0-9-]{1,40}, unique
        host: github.com             # GHES: ghe.example.com (+ apiUrl)
        mode: app                    # app | user | broker
        owners: [jolearningusa]      # repo owners routed here; '*' = any
        repos: []                    # optional allow-list owner/name; empty = all the App can reach
        permissions:                 # requested per token; cannot exceed the App's
          contents: write
          pull_requests: write
          metadata: read
          checks: read
          actions: read
        # mode app
        appId: 123456
        privateKeyRef: GITHUB_APP_PRIVATE_KEY      # ctx.credentials key name, never the key
        # mode user
        clientId: Iv23li...
        # mode broker
        brokerUrl: http://broker.internal/github/token
        brokerTokenRef: GITHUB_BROKER_TOKEN        # ctx.credentials key name
    socketPath: ''                   # default $DSH_HOME/run/github-app.sock
    tokenTtlSafetyMs: 300000         # refresh a cached token 5 min before expiry
```

The first connection whose `host` matches and whose `owners` contains the
repository owner (or `*`) serves a request; none matching is an error that
names the repository. A config with a literal key or token value (anything
that looks like a PEM, `ghs_`, `ghu_`, `ghp_`) fails at load.

### Token sources

| Mode | How a token is made | Acts as | Stored |
|---|---|---|---|
| `app` | Sign a 9-minute JWT with the private key; `GET /repos/{owner}/{repo}/installation`; `POST /app/installations/{id}/access_tokens` with `repositories: [repo]` and `permissions` | `<app-slug>[bot]` | Nothing; tokens cached in memory until 5 min before their 1 h expiry |
| `user` | Device flow with the App's client ID (`POST /login/device/code`, then poll `/login/oauth/access_token`); refresh with the refresh token, no client secret needed for device-flow tokens | The person (only repos both the person and the App can reach) | One credential record `github-app/<connection-id>` (`kind: grant`: access token, refresh token, expiry times) in DSH's credential store |
| `broker` | `POST brokerUrl` with `Authorization: Bearer <brokerTokenRef>` and `{host, repository, permissions}`; answer `{token, expires_at, actor}` | Whatever the broker mints | Nothing; in-memory cache |

GitHub facts this relies on: installation tokens last one hour and can be
narrowed to listed repositories and permissions, never wider than the
installation; expiring user tokens last 8 hours with a 6-month refresh token,
and a device-flow token refreshes without the client secret
([installation tokens](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-an-installation-access-token-for-a-github-app),
[refreshing user tokens](https://docs.github.com/en/enterprise-server@3.18/apps/creating-github-apps/authenticating-with-a-github-app/refreshing-user-access-tokens)).

### Token socket (host side)

The Host half listens on a Unix socket (`0600`, owner = the DSH user) and
answers HTTP:

| Request | Answer |
|---|---|
| `POST /v1/token {host, repository?}` | `200 {token, expires_at, actor}`; `404 github-app/no-connection`, `403 github-app/not-allowed` (outside `repos`), `409 github-app/not-installed` (with the install URL), `401 github-app/not-connected` (user mode before Connect), `502 github-app/upstream` |
| `GET /v1/status` | Connections with id, host, mode, actor, state; no tokens |

`repository` may be missing only when the caller cannot know it (see the `gh`
wrapper); then `user` and `broker` mode answer as usual and `app` mode answers
with an installation-wide token only when the connection routes to exactly one
installation on that host, else `409 github-app/ambiguous-installation`.

`ctx.shellEnv` adds `DSH_GITHUB_APP_SOCKET` (the socket) and
`DSH_GITHUB_APP_GH` (the wrapper's absolute path) to every model shell call.
DSH lets a plugin add only `DSH_*` variables, not change `PATH`.

### Commands the package ships

`bin/dsh-github-app` (Node, `#!/usr/bin/env node`):

- `dsh-github-app credential get|store|erase`: Git's credential helper
  protocol. `get` reads `protocol`, `host`, `path` from stdin (needs
  `credential.useHttpPath=true` so `path` names the repository), asks the
  socket and prints `username=x-access-token` and `password=<token>`. `store`
  and `erase` do nothing (Git cannot save what it never had).
- `dsh-github-app gh <args>` and the link `bin/gh` (same file, chosen by
  `argv[0]`): find the repository from `--repo`/`-R`, `GH_REPO`, a
  `repos/<owner>/<name>/` path in `gh api`, a pull request URL, or the
  current directory's `origin` remote; fetch a token; run the real `gh`
  (first `gh` on `PATH` that is not itself, or `realGh` in config) with
  `GH_TOKEN` set **only in that child's environment**.

Which `gh` the model runs: when the wrapper is the first `gh` on `PATH`
(platform images link it into `/usr/local/bin/gh` and keep the real one in
`/usr/bin`), the runtime context says `gh`; otherwise it says
`"$DSH_GITHUB_APP_GH"`. The check on the Plugins page reports which applies.

forge-github gets `ghCommand: <package>/bin/gh` (the plugin writes this
override into the profile on **Set up Git**, or the platform renders it).

**Set up Git** runs:

```bash
git config --global credential.https://github.com.helper '!"<node>" "<pkg>/bin/dsh-github-app" credential'
git config --global credential.https://github.com.useHttpPath true
```

(one pair per configured host). **Check** reports whether these are present.

### Plugins page account

One `ctx.connectorAccounts` registration per connection, key
`@jolearningusa/dsh-github-app#<id>`:

| Phase | Status line | Buttons |
|---|---|---|
| `unchecked`/`checking` | Checking GitHub App… | |
| `connected` | Connected as `<actor>` via `<app-slug>` on `<host>` · Git helper set up / not set up | Check, Set up Git, Disconnect (user mode) |
| `disconnected` (user mode) | Not connected | Connect (device flow through `ctx.authorization`) |
| `unavailable` | Misconfigured: key missing / App not found / broker unreachable | Check |

The check signs a JWT and calls `GET /app` (app mode), `GET /user` (user
mode) or `GET /v1/status` on the broker. It never mints a repository token.

### Services and activation

DSH refuses `ctx.<service>` unless the plugin declared the service, so:

- `inject = ['credentials', 'systemPrompt', 'shellEnv']`, on both the module
  and its default export (DSH's loader reads the default export). These are
  required: without DSH's credential store the plugin does not start, rather
  than keeping grants in memory.
- `connectorAccounts` and `authorization` are optional and are read only inside
  `ctx.inject([...], scope => …)`.
- `apply` returns nothing (DSH rejects any other return value). The socket,
  prompt section, shell variables, account and sign-in flow are all withdrawn
  when the plugin is switched off, so it can be switched on again.

### Model experience

One `ctx.systemPrompt` section, at most a few lines. In Agent OS `user` mode,
when the person is connected:

> GitHub: connected as <login> for jolearningusa on github.com. Use
> `git` and `gh` (or `"$DSH_GITHUB_APP_GH"` when the wrapper is not on
> `PATH`) as usual; credentials are supplied automatically for each
> repository. Do not run `gh auth login`, ask for tokens, or write tokens to
> files. If a push fails with "not installed", tell the user to install the
> GitHub App on that repository. If GitHub is not connected, tell the user to
> open the Plugins page and click Connect.

In `app` or `broker` mode the same section names `<app-slug>[bot]` instead of
the person's login.

## Boundaries: security, privacy, data

- The private key is read through `ctx.credentials` when a JWT is signed and
  is never logged, cached on disk or passed to a child.
- Tokens exist only in plugin memory, in the socket answer, and in the
  environment of one `gh` child or one Git helper's stdout. They are never in
  `DSH_HOME` files, config rows, the profile, logs or the model's context. User
  mode's refresh token is the one exception: it sits in DSH's credential store
  as a record, like every other DSH connector grant.
- Whatever can open the socket can get a token for the routed repositories.
  That is the agent's own shell, on purpose: the agent needs to push. Limit
  blast radius with `repos`, `permissions`, short token lifetimes and (in
  agent-os) the guard plugin; do not give the App admin or org permissions.
- Every token is narrowed to one repository unless the caller cannot name
  one (see the socket rules).
- Logs are content-free: connection id, repository full name, mode, status,
  expiry, timings.

## Failure modes

| Case | Behaviour |
|---|---|
| App not installed on the repository | `409 github-app/not-installed`; Git prints the helper's stderr line with `https://github.com/apps/<slug>/installations/new` |
| Private key missing or wrong | Account `unavailable` "private key not set / rejected by GitHub"; helper fails without prompting |
| Clock skew | JWT `iat` is set 60 s in the past (GitHub's advice) |
| User token expired, refresh token expired or revoked | Account goes `disconnected`; helper fails with "reconnect on the Plugins page" |
| Broker down or 5xx | `502 github-app/upstream`; cached unexpired tokens are still served |
| Two connections claim the same owner | Load fails, naming both ids |
| Real `gh` not installed | Wrapper exits 127 with "gh not found"; forge-github reports `unavailable` |
| Rate limit on token minting | Tokens are cached per repository; a 403 with `x-ratelimit-remaining: 0` is reported with its reset time |

## Acceptance criteria

- AC-1: With an `app` connection, `git clone`, commit and `git push` to a
  private repository the App is installed on succeed from a model shell call,
  with no prompt.
- AC-2: `gh pr create` from the same shell opens a PR authored by
  `<slug>[bot]`; DSH's PR panel (forge-github with `ghCommand` set to the
  wrapper) shows it with its checks.
- AC-3: A push to a repository outside `repos`, or one the App is not
  installed on, fails with the documented error and no prompt.
- AC-4: `grep -r` for the minted token over `DSH_HOME`, the workspace and the
  DSH log directory finds nothing after AC-1 and AC-2; `env` in a model shell
  shows no `GH_TOKEN`.
- AC-5: A token cached for one repository is not served for another (unit
  test of routing and the cache key).
- AC-6: In `user` mode, Connect completes the device flow, the account shows
  the person's login, `gh pr create` opens a PR authored by that login, and
  an expired access token is refreshed without a prompt. Before Connect,
  `git push` and `gh pr create` fail with `github-app/not-connected` and no
  prompt. After Connect, `grep -r` for the access token and refresh token
  over `DSH_HOME`, the workspace and the DSH log directory finds nothing; the
  grant lives only in DSH's credential store.
- AC-7: In `broker` mode the plugin stores nothing and serves tokens from a
  stub broker; broker errors map to the socket errors above.
- AC-8: The plugin's entry in `catalog/index.json` passes
  `parseMarketIndex` and installs through DSH Discover.
- AC-9: Under DSH's own Cordis and services at the pinned version, the plugin
  starts, registers everything above, withdraws it when switched off, and
  starts again (`test/dsh/`).

## Verification

```bash
cd catalog/harness-plugins/github-app
node --test test/*.test.ts            # JWT signing with a test key, routing, credential protocol, repo detection, socket errors (GitHub stubbed)
npm ci --prefix test/dsh && node --test test/dsh/*.test.ts   # activation under DSH's real Cordis and services
scripts/gen-harness-index --check     # from the repo root
# by hand in a DSH shell, against a real test App on a throwaway repo:
git clone https://github.com/<owner>/<test-repo> && cd <test-repo>
git commit --allow-empty -m test && git push
gh pr create --fill
grep -r "ghs_" "$DSH_HOME" . || echo clean
# user mode (Agent OS): Plugins page Connect, then the same push and PR as the person
grep -rE "ghu_|ghr_" "$DSH_HOME" . || echo clean
```

## Rollout and rollback

| Slice | What |
|---|---|
| GA1 | `app` mode, token socket, credential helper, `gh` wrapper, runtime context, tests (AC-1..AC-5) |
| GA2 | Plugins page account, **Set up Git**, `ghCommand` override for forge-github |
| GA3 | `broker` mode (AC-7). Kept as an available mode; Agent OS does not use it for the user-facing path |
| GA4 | `user` mode with device flow and refresh (AC-6). Agent OS user-facing path (agent-os CW4) |
| GA6 | Optional: register GitHub's MCP server through `ctx.mcpManager`, authorized by the same connection (see Connectors tab, MCP and this plugin) |
| GA5 | Publish: entry in `catalog/index.json` (AC-8), npm `@jolearningusa/dsh-github-app`, README in English and Chinese; offer it upstream to DSH's `connector/` group |

Rollback: remove the row (or switch the bundle off). The credential helper
lines stay in Git's config and fail closed; **Set up Git** has an undo that
removes them.

## Publishing to the community

1. Our public catalog index already works as a DSH Discover source: anyone
   adds `git+https://github.com/jolearningusa/llm-agents.git?path=catalog%2Findex.json`
   on DSH's Discover page and installs the plugin from a pinned commit.
2. GA5 also publishes to npm, so it installs by name and shows in DSH's npm
   based sources.
3. DSH ships no community index by default, so the widest reach is a PR to
   `deepseek-ai/deepseek-harness` proposing it for `packages/connector/`
   (their README and translation rules apply).

## Open questions

1. Package name: `@jolearningusa/dsh-github-app` (proposed) or a neutral
   scope for the community version?
2. ~~Default mode for Agent OS~~ Decided 2026-12-20 (later the same day):
   personal connect. Agent OS uses `user` mode (GA4, device flow). A person
   connects their own GitHub account on the DSH Plugins page. `app` and
   `broker` stay available modes in this plugin. The earlier same-day
   decision for bot / `broker` is superseded.
3. Offer it upstream to DeepSeek once GA2 works, or keep it in our index only?
4. Do GA6 (GitHub MCP tools from the same connection), or leave GitHub MCP as
   a custom server people add themselves?
