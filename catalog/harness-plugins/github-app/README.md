# `@jolearningusa/dsh-github-app`

DSH harness plugin that connects GitHub through a GitHub App. Spec: [`docs/specs/github-app-connector.md`](../../../docs/specs/github-app-connector.md).

Agent OS uses **user mode**: a person connects their own GitHub account on the DSH Plugins page with GitHub device flow (`https://github.com/login/device`). `app` and `broker` remain available modes.

## What the Plugins page shows

One account per connection, key `@jolearningusa/dsh-github-app#<id>`. Default connection id `agent-os`, title **GitHub App: Agent OS**.

| State | Status | Buttons |
|---|---|---|
| User mode, no grant | **Not connected** | Connect |
| Connect in progress | User code shown; page opens `https://github.com/login/device` | Open GitHub, Cancel |
| After approval | **Connected as `<login>`** | Check, Set up Git, Disconnect |
| After Disconnect or expired refresh | **Not connected** | Connect |
| Missing Client ID | Misconfigured | Check |

Connect runs the GitHub App device flow, stores grant `github-app/<connection-id>` (`kind: grant`) in DSH's credential store, and never asks the person to paste a token. Disconnect deletes that grant. Git and `gh` then fail closed with `github-app/not-connected`.

## Operator setup

1. Create one GitHub App per platform. Webhook off. Enable **Device Flow** and **Expire user authorization tokens**. Copy the **Client ID**.
2. Replace the documented placeholder `GITHUB_APP_CLIENT_ID` in the plugin config with that Client ID. The Client ID is public. Do not put a private key, client secret, or token in config, fixtures, or logs.
3. Until the operator sets the real Client ID, the account stays misconfigured and Git/`gh` fail closed.

Default config (`cordis.patch.yml`):

```yaml
connections:
  - id: agent-os
    host: github.com
    mode: user
    owners: ['*']
    clientId: GITHUB_APP_CLIENT_ID
```

User mode needs `clientId` only. It does not need `appId` or `privateKeyRef`.

## git and gh

The host listens on `$DSH_HOME/run/github-app.sock` (`0600`) and answers `POST /v1/token` and `GET /v1/status`. Model shells get `DSH_GITHUB_APP_SOCKET` and `DSH_GITHUB_APP_GH`.

- `bin/dsh-github-app credential get|store|erase` is Git's credential helper. `store` and `erase` are no-ops.
- `bin/gh` is the same program. It finds the repository, fetches a token from the socket, and runs the real `gh` with `GH_TOKEN` only in that child.

**Set up Git** writes the helper into Git's global config. Platforms may preset the helper and point forge-github `ghCommand` at `bin/gh`.

## Tests

```bash
cd catalog/harness-plugins/github-app
node --test test/*.test.ts
npm ci --prefix test/dsh && node --test test/dsh/*.test.ts
```

`test/dsh/` starts the plugin under DSH's real Cordis and services at the version pinned in `test/dsh/package.json`. Keep that version in step with the DSH version agent-os runs.

GitHub is stubbed. Tests do not use a real Client ID, private key, or token.
