# tm2

Things that matter to me: one native desktop app for the work that needs your attention.
Rust and egui, macOS and Linux, one binary that is both the window and its background service.

## What it does

- **Reviews**: your pull request review queue, grouped by your team and everyone else. Agents triage and brief each one; you dismiss, review or stamp from the list.
- **Agents**: conversations with Claude, Codex and other coding agents in any folder, with an embedded terminal.
- **Jobs**: work agents carry out on their own in a git worktree, stage by stage, pausing for you where you choose.
- **Inbox**: your own pull requests and what each one is waiting on.
- **Signals, Ideas, Security, Support**: scheduled agents that report what is worth your time.
- **Usage and Log**: every agent run's tokens and cost, and every decision an agent or the app made.

## Principles

- Fast and small: a first frame in about 130 ms, 0% CPU when idle, about 50 MB for the window.
- Any agent: work is assigned to profiles, not to one vendor.
- Everything tracked: tokens, cost and tags for every run, with budgets that stop spending.
- Everything audited: automatic approvals and agent decisions are logged and announced.
- Everything configurable, in the Settings window.
- Credentials are reused from the tools you already signed in to (`gh`, each agent's own login). Other keys live in the system secret store.

## Build and run

```sh
cargo build --release
./target/release/tm2
```

It needs the GitHub CLI signed in (`gh auth login`), and whichever agents you want to use installed and signed in.

The design, the state of each part and what is not built yet are in [docs/design.md](docs/design.md).
