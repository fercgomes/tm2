# tm2 design

tm2 ("things that matter to me") is a native desktop app that replaces Herdr and the custom mods built on it. It is written in Rust with egui.

Goals, in order:

1. **Snappy.** The window opens with the last known data and never shows a loading skeleton. Every action shows its result at once and is sent in the background.
2. **Old-school native feel.** Toolbar, list, detail pane, status bar, menus and full keyboard use, as in the Relay sample at `~/tauri`.
3. **Built from primitives.** Features are compositions of a few primitives. Nothing about PR review, jobs or ideation is special-cased in the core.
4. **Any agent, any model.** Claude, Codex, opencode, pi and others are interchangeable. So are LLM APIs and decision models.
5. **Everything is tracked.** Every model invocation records tokens, cost and tags.

## Decisions

| Topic | Decision |
|---|---|
| Name and location | `tm2`, at `~/tm2`. Window title "Things That Matter To Me". |
| Platforms | macOS and Linux from the first version. |
| Audience | One user now. Nothing personal in code: repos, team and paths live in config so a teammate can run it. |
| Processes | One binary. `tm2 daemon` owns agents, syncing and scheduling. `tm2` is the window. |
| Window | One window with a section switcher. Each section has a toolbar, list, detail and status bar. |
| Agents on screen | Native transcript first. Embedded terminal is a later phase; until then a button opens the worktree in the user's terminal. |
| Extending | Screens are Rust. Workflows, prompts, runner profiles and rules are TOML and markdown files. |
| Credentials | Reuse existing logins (`gh`, each agent's own login). Other keys go in the OS secret store. No secrets in tm2's files, no OAuth apps. |
| Agent permissions | Autonomous job agents are allowed everything. |
| Spending | Usage report plus budgets. Hitting a budget pauses the affected work and asks. |
| Attention | Menu bar or tray count, system notifications, and a Slack DM for things that wait too long. |
| Migration | Import settings (guiding principles, review preferences, stage prompts, rules). Data starts fresh. Herdr keeps running until the switch. |
| First feature | PR review. |
| Review code access | A local clone per repo and a worktree per PR. |
| Build process | This document, then phase by phase with a stop after each. |

## Scope

Sections, in build order:

1. **Reviews**: PRs waiting for the user's review.
2. **Agents**: ad-hoc agent sessions in any repo or worktree.
3. **Jobs**: the autonomous pipeline (today's Factory).
4. **Inbox**: the user's own PRs, CI state and merge queue position (GitHub and Trunk).
5. **Signals**: the ranked feed from PostHog, Slack and other sources.
6. **Ideas**: ideation fed by signals and the guiding principles.
7. **Security and Support**: SecurityHog findings and support tickets.
8. **Usage**: tokens and cost by feature, workflow, job, model and tag. Budgets.

Out of scope: terminal multiplexing, user-scriptable screens, onboarding and packaging for strangers.

## Primitives

### Store

One SQLite file. It holds every record (PRs, jobs, ideas, signals, runs, pending actions, settings that are not in config files). The daemon writes synced data. The window writes only commands and pending actions, from a background thread. The window reads the file directly and keeps in memory only what is on screen, so opening it needs no daemon round trip.

### Connectors

A connector talks to one outside service. Each has two halves:

- **Sync** keeps the service's records in the Store fresh, on a schedule and on demand.
- **Act** performs writes (approve, comment, merge, send a message).

Planned connectors: GitHub, Trunk, Slack, PostHog, SecurityHog, and the support desk.

GitHub uses one batched GraphQL query per sync and conditional requests, which cost no rate limit when nothing changed.

### Actions

Every write to an outside service is a row in the Store:

- an idempotency key, so the same action is never applied twice (no double approvals);
- the change to show on screen right away;
- a state: pending, sent, confirmed or failed.

The window applies pending actions on top of synced data. The daemon sends them, then confirms or rolls back with a visible error and a retry. Before sending, an action checks the service for an equal action already applied.

### Runners

A runner executes one model invocation. There are three kinds:

| Kind | For | How |
|---|---|---|
| Agent | Work that reads code or uses tools, from seconds to hours | ACP (Agent Client Protocol) over stdio. Fallbacks: the agent's headless JSON mode, then a plain terminal. |
| LLM | One prompt in, text or structured data out | Provider HTTP API |
| Decision | Pick one, score, true or false | Decision model API such as TypeSafe's Jev |

Features ask for an outcome (a work session, a text, a decision) through a named **profile**. The profile in config says which runner, agent and model serve it. Swapping Codex for opencode, or an LLM for Jev, is a one-line config change.

Each agent declares what it supports (resume, permission requests, cost reporting, MCP). The window hides what an agent cannot do.

MCP servers are configured once in tm2 and passed to every agent session.

### Runs

Every invocation by any runner is a Run row: runner kind, profile, model, provider, tokens in, out and cached, cost, duration, outcome, and tags. Tags always include the feature, workflow, stage and the item served (PR, job, idea); custom tags can be added in config.

Cost comes from the runner when it reports one. Otherwise tm2 computes it from a price table in config.

Budgets are checked before a run starts and while an agent run is in progress. A run that would cross a budget is paused and raised as something that needs the user.

Recording is part of the runner primitive, so no feature can run a model untracked.

### Workflows

A workflow is a data file: a list of stages. Each stage has a runner profile, a prompt template, a done condition and optionally a human gate. The daemon advances items through stages, restarts runs that died and survives its own restart.

- **Jobs** is a workflow: clarify, spec, spec review, build, QA, PR, babysit. Clarify and spec approval are human gates. Everything from build on is autonomous.
- **Review** is a workflow: brief, triage, review agents, optional automatic approval.
- **Ideation** and **Signals ranking** are workflows.

The guiding principles document is available to every prompt template.

### Attention

Anything that waits on the user (a gate, an agent question, a failure, a budget pause) is one record type. It feeds the menu bar count, system notifications, the in-app list and, after a configurable wait, a Slack DM.

## Performance rules

Speed is the first principle of this project and low memory use is the second. When either conflicts with convenience in the code, convenience loses. Where the two conflict with each other, speed the user can feel wins, and the cache that buys it gets a size limit. These rules apply to every phase:

1. **The frame never waits.** The UI thread does no network, no disk and no process calls. It paints from memory. All other work runs in the daemon or on background threads and hands back finished data.
2. **Show first, confirm later.** Every user action changes the screen in the same frame. The outside service is told afterwards.
3. **Open with data.** The window paints its last known state on the first frame. No skeletons, no spinners in place of content. A spinner may sit next to content that is being refreshed.
4. **Paint only on change.** No repaint loop when idle. The window repaints on input or when the daemon reports new data. Idle CPU use is zero.
5. **Draw only what is visible.** Lists and diffs render only the rows on screen, at any size.
6. **Fetch only what changed.** Connectors use conditional requests, batched queries and incremental sync. Nothing is refetched whole on a timer.
7. **Do work once.** Parsed diffs, highlighted code, laid-out text and query results are cached and invalidated by the data they came from.
8. **Hold only what is on screen.** The Store on disk is the source of truth. Memory holds the visible list and the open item, not every record. Opening another item drops the previous one's diff and transcript.
9. **Every cache has a limit.** A cache without a size cap or an eviction rule is a leak.
10. **Compact data.** Large texts are stored once and referenced by range. Records are parsed into typed structs, never kept as loose JSON trees. Buffers are streamed, never copied whole.
11. **Small dependencies.** No async runtime, HTTP stack or framework heavier than the job needs. Each new dependency is weighed for binary size and resident memory.
12. **Measure it.** The budgets below are checked with real numbers before a phase is called done. A change that breaks a budget is a bug.

Budgets:

| What | Budget |
|---|---|
| Launch to first painted frame with data | 150 ms |
| Switching section or selecting an item | Next frame (16 ms) |
| Frame time while scrolling a 5,000-line diff or a 1,000-row list | 8 ms |
| Action click to visible result | Next frame |
| Idle CPU with the window open | 0% |
| Daemon memory at rest | 30 MB |
| Window memory the app itself allocates, with a 5,000-line diff open | 60 MB |
| Window memory growth after opening 100 items in a row | 0 |

## Layout of the code

A Cargo workspace:

| Crate | Contents |
|---|---|
| `tm2-core` | Store, Actions, Runs, Workflows, config loading. No UI, no network. |
| `tm2-connectors` | GitHub first, then the others. |
| `tm2-runners` | ACP client, LLM and decision clients, price table. |
| `tm2-daemon` | Scheduler, sync loops, socket server, notifications, tray. |
| `tm2-ui` | egui app. Theme ported from the Relay sample (`~/tauri/src/style.rs`). |
| `tm2` | The binary: `tm2` opens the window, `tm2 daemon` runs the service. |

Window and daemon talk only through the Store. The daemon writes synced data, the window leaves commands and pending actions there, and each side notices the other's commits by polling SQLite's change counter four times a second, which costs no measurable CPU. There is no socket and no protocol to keep in step. The window starts the daemon if none is running; the daemon exits when its binary is replaced, so a rebuild or update takes effect on the next launch.

Platform-specific parts (start at login, secret store, notifications, tray) sit behind small interfaces with a macOS and a Linux implementation each.

Config lives in `~/.config/tm2/`: `config.toml`, `profiles.toml`, `workflows/*.toml`, `prompts/*.md`, `principles.md`. Data lives in the platform data directory.

## First feature: PR review

All four behaviors are in the first version:

- **Queue** of PRs waiting for review, opening instantly from the Store.
- **Briefs and triage**: a short summary and a suggested verdict per PR.
- **Review agents**: several agents per PR, each from one angle, with findings shown next to the code. The user picks which findings to post.
- **Actions**: post comments, approve, request changes, all optimistic and idempotent.
- **Automatic approval rules**, using the same idempotent approve action.

## Phases

Each phase ends with something to try.

1. **Shell.** Workspace, window, section switcher, theme, menus, keyboard navigation, empty Store.
2. **Reviews, read-only.** GitHub connector, sync, the queue and PR detail with diff. Daemon and socket.
3. **Review actions.** The Actions primitive: approve, comment, request changes.
4. **Runners and Runs.** ACP agent runner, LLM and decision runners, usage recording, price table.
5. **Review workflow.** Clones and worktrees, briefs, triage, review agents, findings on the diff, approval rules.
6. **Usage and Attention.** Usage section, budgets, tray count, notifications, Slack DM.
7. **Agents.** Ad-hoc sessions with native transcript.
8. **Jobs.** The workflow engine at full size, settings import from Factory.
9. **Inbox, Signals, Ideas, Security and Support.**
10. **Embedded terminal.**

## Status and measurements

Phases 1 to 3 are built, and the first half of phase 4 (runners and usage records; see below). Measured on the release build, macOS, with a real queue of 6 pull requests (the largest diff is 3,500 changed lines):

| What | Budget | Measured |
|---|---|---|
| Launch to first frame with data | 150 ms | 120 to 154 ms warm. The window framework's own start-up is 107 to 138 ms of that; tm2's code adds about 15 ms. |
| Frame time scrolling a 5,000-line diff and a 1,000-row list together | 8 ms | Median 1.6 ms, 99th percentile 3.1 ms |
| Idle CPU, window and daemon | 0% | 0.0% each |
| Daemon memory at rest | 30 MB | 6 MB |
| Window memory the app allocates | 60 MB | 25 MB |
| Window total footprint, idle | none set | 49 MB |

Run the frame-time benchmark with `TM2_BENCH=1 tm2`. Launch time is printed to standard error on every start.

The review list shows what the old Herdr list showed: author picture, CI state, title, draft, repository and number, author, review standing ("2/7 reviewed"), comments with open and resolved threads, size, and how long the pull request has waited for you. It is grouped into Your team, Everyone else and Dismissed, oldest wait first. The agents' triage (Safe to stamp or Needs you, plus the kind) shows on each row once the pull request has been reviewed. One-click Stamp is the Review dialog for now.

Each section button has an icon and a count of what is pending there. Names are hidden on unselected sections below 1,400 points of window width. Only Reviews has a count so far.

Phase 4 so far:

- `tm2 run <profile> [prompt]` runs a prompt through a profile and records the run. `tm2 usage` prints totals per profile and model.
- Agents are driven through each one's non-interactive JSON mode, not ACP. Only opencode speaks ACP natively on this machine; Claude and Codex would need adapters that are not installed. One-shot runs are all the review workflow needs, so the ACP client is deferred to the ad-hoc sessions phase, where a live two-way session is required.
- Checked live: Claude and Codex. Written but failing on this machine for reasons outside tm2: pi (its login has expired) and opencode (it cannot reach its provider). The opencode reader has never seen a successful run.
- The direct model API runner (OpenAI chat format, key from the system secret store) is written and untested: no key is stored.
- Not started: the decision runner for Jev (needs a key and its request format), budgets, and the Usage section in the window.
- Cost note: Claude with its default model cost $0.49 for a one-word answer, because each run loads about 30,000 tokens of setup. Profiles for small jobs must name a cheap model; `brief` uses Haiku at under one cent.

Phase 5 so far (review workflow):

- The daemon reviews each pull request once per commit on a background thread: a triage run (profile `review`) and a reading brief (profile `brief`), two pull requests per 30-second pass. Prompts, principles and the answer format are carried over from the old Herdr engine; the files are in `~/.config/tm2/` (`principles.md`, `review/principles.md`, `review/prompt.md`).
- Agents that read pull request text run sandboxed: no tools, none of the user's settings, an empty folder.
- `[budget] daily` in the config refuses runs once the day's known cost reaches it. Codex reports no cost, so its runs do not count until a price is configured.
- `[review] auto_stamp` approves pull requests the agent marks safe to stamp. It is off; the old Herdr setup had it on.
- The window shows the triage on each row, the agent's summary and comments above the diff, and the brief in place of the diff (Brief button, Cmd+B).
- Checked live: triage and brief ran on real pull requests through Codex and the list shows the result. Not yet looked at: the summary panel and the Brief view.
- Agent comments can be ticked and are posted as line comments with the next review. Review Again throws the agents' review away so the daemon makes a new one. Both are unexercised: no real review has been sent.
- The summary panel and the list triage were checked in screenshots against real agent output. The Brief view was not looked at.
- Not built: comments drawn inline at their diff lines, a per-PR local checkout for deeper agent reviews, review agents per angle as in the first mock.

Phase 6 so far:

- The Usage section lists runs, failures, tokens and cost per profile and model, with today's and all-time cost in the status bar. Not built: breakdown by tag (feature, workflow, pull request), per-feature and per-job budgets, pausing with a question when a budget is hit (today a run is refused with an error).
- The daemon shows a system notification when the agents mark a pull request as needing you and when a review fails to send (`osascript` on macOS, `notify-send` on Linux). Not built: menu bar or tray count, Slack DM, a setting to turn notifications off.

Built after that (each checked with a real run unless noted):

- Agents section: sessions with Claude or Codex in any folder, continued through each agent's own resume (`claude --resume`, `codex exec resume`), so no ACP client yet. One message runs at a time. Answers arrive whole, not streamed. Sessions run with the agent's default permissions, so in non-interactive mode an agent may refuse to write files; nothing was decided about allowing more. Checked: a two-turn Codex session that remembered the first turn. Not checked: Claude sessions, the New Session form and the composer (clicks cannot be driven from here).
- Jobs section: a job gets its own worktree (`<data>/worktrees/<id>`) and branch (`tm2/<id>`), and runs the stages in `~/.config/tm2/workflows/job.toml` (imported from the old Factory: spec, build, qa, pr; gates after spec and qa). Stage agents run with permission to do anything, as decided. Notes live in `.tm2/` in the worktree, kept out of commits through the repository's `info/exclude`. Checked: spec, build and qa on a scratch repository, with a commit and a passing QA report. Not checked: the pr stage (it would open a real pull request), New Job form, Continue, Stop and Delete buttons. Not built: the clarify stage (needs a conversation inside a job), babysitting a pull request, sending a failed QA back to build on its own, removing worktrees, more than one job at a time, the old pull request reviewers and labels.
- Inbox section: your own open pull requests with what each needs (fix CI, address changes, answer threads, ready to merge); a click opens GitHub. Not built: the Trunk merge queue, acting from tm2.
- Log section and the status bar activity indicator: see Auditability above.

- Signals, Ideas, Security and Support share one mechanism, feeds: a file in `~/.config/tm2/feeds/` names a section, an interval, a profile, the tools the agent may use and a prompt; the daemon runs it when due and stores the items it reports (kind `item`), unread until opened. Ten feed files were imported from the old signal sources, the ideas setup and SecurityHog. All are `enabled = false`: their agents read text written by others while holding tools (the PostHog tool can also write), so turning each on is the user's call. `tm2 feed <name>` runs one now. Checked: a self-test feed through a real agent, and the list on screen. Not checked: any real feed, since none is enabled, and whether a headless Claude run can reach the claude.ai connectors the tool names refer to.
- The window title shows the total pending count across sections.

Measured on 2026-12-13 with all sections built: first frame 160 ms after launch, idle CPU 0.0% for window and daemon, binary 12.4 MB. Idle memory footprint: window 46.5 MB, daemon 5.7 MB (four worker threads, each with its own Store connection).

Built in the last pass (2026-12-13):

- Layout: sections are a sidebar (icon, name, pending count) in place of toolbar icon buttons; the toolbar starts with the section name and holds only its actions. Agent-written text is drawn as markdown (headings, bullets, bold, code).
- Live progress: Claude runs in stream mode and Codex events are read as they come, so an open session or job stage shows what the agent has said and run so far. Checked: Claude still answers in stream mode. Not checked on screen.
- Agent comments are drawn in the diff under their line (tested by a unit test, not seen on screen).
- Embedded terminal: a Terminal toggle in Agents and Jobs runs the user's shell in the session's folder or the job's worktree, on alacritty's terminal engine with our own drawing. Checked: the shell prompt draws with colors. Not checked: typing, resizing, full-screen programs. Known: no text selection or copy, glyphs missing from the font draw as boxes, at most four terminals stay open.
- Menu bar item with the pending total (macOS); the window title carries it everywhere.
- Budgets per feature (`[budget.features]`), logged once a day when hit. A hit still refuses runs; it does not ask.
- Usage can be grouped by feature.
- Inbox shows a pull request's place in the Trunk merge queue when `[trunk] checkout` is set. The parser follows the old Herdr one and is unit tested, but Trunk is not logged in on this machine, so it was never read live.
- Slack DM for every notification (`[notifications] slack_user`, token in the secret store) and the Jev runner (`runner = "jev"`): written, never run, no credentials here.
- New Job and New Session offer the git repositories found under the home folder.
- `cargo check` passes on Linux in a container (rustc 1.100). Never run there.

Added 2026-12-13, later pass: Inbox rows are selectable (double-click opens GitHub) with toolbar actions Open on GitHub and Start Job, which opens New Job with the matching local checkout and a request written from what the pull request needs. Feed items have the same Start Job button. Deleting a job removes its worktree when git finds it clean (the branch stays; a dirty worktree is kept), logged either way. New Session reopens on the last agent and folder. The folder picker is one field with a menu of discovered repositories. `TM2_FORM=1` with `TM2_SECTION` opens that section's form for screenshots. A job started from a pull request still gets a new `tm2/<id>` branch from the checkout's HEAD; the request tells the agent to start from the pull request's branch.

Review list quick actions (2026-12-13): every row has Dismiss (Restore in the Dismissed group) and Stamp, which approves at once; Stamp is filled when the agents marked the pull request safe to stamp. The open pull request's summary panel has the same Stamp, which also posts the ticked agent comments. `[review] stamp_body` is the text posted with an approval that has no note. Stamp has never been clicked against GitHub.

Review detail (2026-12-13): the detail pane is closed at launch and the list fills the window; clicking a row, the Details button or Space opens it, and Esc or its close button hides it. The pane has tabs in reading order: Review (brief, the agents' review with tickable comments, then Stamp and Review), Description, Diff, Comments. Comments are GitHub's review threads, fetched on demand (window writes `command`/`threads`, daemon stores kind `threads`). The top toolbar holds only queue actions (Sync, previous, next, Details); everything that acts on one pull request is in its header, grouped as decide (Stamp, Review), look further (Review Again, Open on GitHub), set aside (Dismiss), each with an icon and a tooltip. The daemon now handles requests that arrived while a sync was running.

Settings (2026-12-13): a window of its own (`crates/ui/src/settings.rs`), opened from the sidebar foot, Cmd+comma, the app menu, the menu bar item's menu, or the gear beside the Reviews toolbar's Auto-approve switch. It edits these keys of `config.toml` with `toml_edit`, so comments and every other key stay as written: `[review] auto_stamp, auto_stamp_ci, auto_stamp_team, agents, per_pass, stamp_body`, `[notifications] enabled, slack_user`, `[budget] daily`, `[sync] every_seconds`, `[trunk] checkout`. A value is written when it is no longer being typed or dragged, and each write is logged as "Changed settings". Profiles, prices, per-feature budgets and feeds are still edited in the file. Automatic approval gained two guards: `auto_stamp_ci` (on by default) and `auto_stamp_team` (off by default). Every manual Stamp asks for confirmation first. Never clicked: the Settings controls, the menu bar item's menu.

Settings are the only way to configure (2026-12-13, on request: "everything should be in the settings UI, no config files"). The Settings window has tabs General (notifications, budgets overall and per feature, sync, merge queue), Reviews (automatic approval and its guards, review agent, stamp text, the three review prompt texts), Agents (profiles, prices, model API), Feeds (every feed's switch, schedule, profile, prompt and tools, plus what you care about), Jobs (the stages of a job) and Keys (secrets, written to the system secret store through the tool's input, never a command line). The values still live in files under `~/.config/tm2` as storage; nothing in the app tells the user to open them. Every write is checked with `tm2_runners::check` first, so the daemon never meets a file it cannot read. Feed and job-stage files are rewritten whole (their old comments are gone on first save); `config.toml` is edited in place. Not built: reordering job stages, more than one workflow, moving storage into the Store.

Still not built: clarify stage and pull request babysitting in Jobs, sending failed QA back to build, more than one job or session at a time, a job worktree made directly on an existing pull request branch, acting on the merge queue, an Edit menu, selecting text in the diff, ACP, review agents per angle, a per-PR checkout for reviews.
- `TM2_SECTION=<n> tm2` opens a throwaway window on a section without touching saved state, for screenshots.

Auditability (a principle, added on request): every decision an agent makes and everything tm2 does on its own or on request is appended to an audit log in the Store (kind `audit`: when, who, what, subject, detail). tm2 never changes or removes entries. Logged so far: triage decisions with their reason, review failures, automatic approvals, reviews asked for and sent or failed, dismissals, agent session turns. Any new feature that decides or acts must log. The Log section shows the newest 500. Automatic approvals also raise a system notification.

The status bar's right corner names the outside calls in progress (GitHub sync, sending a review, each agent run); the daemon keeps them in kind `activity`.

Configurability (a principle, added on request): behavior a person might want different is a key in `~/.config/tm2/config.toml` with a default. So far: profiles (runner and model per kind of work), prices, `[budget] daily`, `[review] auto_stamp`, `agents`, `per_pass`, `[notifications] enabled`. Still constants: sync interval (60 s), diff size limits, the notification kinds individually.

Known gaps:

- **Graphics memory while animating.** During continuous repainting the graphics driver holds about 170 MB in 4 MB blocks. It is released within 2.5 seconds of going idle. The cause is not yet found.
- **Renderer choice.** The Metal renderer (wgpu) is used because the OpenGL one held 166 MB at all times. It adds 2.4 MB to the binary.
- **Sending reviews is untested against GitHub.** Approve, request changes and comment are covered by a test with a stand-in for GitHub (sent once, never twice, failure and retry). No real review has been submitted, because that needs a pull request the user actually wants to review.
- **Codex and unpriced models.** Codex reports tokens but no cost. Add its model to `[prices]` in the config to get a cost.
- **Linux.** Never compiled or run.
- **Diff text** cannot be selected or copied yet.

## Open questions

- **ACP coverage.** Which of Claude, Codex, opencode and pi speak ACP today, directly or through an adapter, and what each adapter leaves out. To be verified in phase 4.
- **Trunk.** Whether Trunk has an API good enough for a connector.
- **Slack credential.** Slack has no CLI login to reuse, so the DM needs a token in the secret store.
- **Linux tray and notifications.** Behavior differs across desktops; which desktop to test on.
- **Decision model use.** Which decisions go to Jev first (triage verdict and signal ranking are the candidates).
- **Dev stack rule.** Job agents are allowed everything, but today's rule "never start the dev stack in a worktree" still stands as a prompt rule unless enforced through permissions.

Decided 2026-12-13: Jobs, Inbox, Signals, Ideas and Security are removed, code included, to finish Reviews and Agents first. Support stays as the one fed section, with Usage and Log. They come back later, rebuilt from this document and git history (the last commit with them is e583141). The Jobs stage editor, the merge queue checkout setting and the "jobs" budget left Settings with them. Existing feed files under `~/.config/tm2/feeds` for the removed sections are left on disk, disabled.

Agent sessions now carry a model, a thinking effort and a permission mode (read only, edit files, full access), picked when starting and changeable before any message. The model lists come from each provider, refreshed by the daemon every six hours: Codex through `codex debug models` (which also gives each model's efforts), Claude through Anthropic's models endpoint with the "anthropic" key from the Keys tab. Without that key the Claude list shows why and offers only Default.

Later the same day: Support and the feeds behind it are removed too (section, Settings tab, "What you care about" text, daemon schedule, `tm2 feed` command, feed budget). The app is now Reviews, Agents, Usage and Log. Feed files and reported items already stored are left where they are, unused.

Agents are terminals now (2026-12-13): each session runs `claude`, `codex` or the user's shell in a folder inside tmux, on tm2's own server (`tmux -L tm2`, config in the data folder: no prefix key, no status line, mouse on, the screen kept after the program exits). tmux owns the processes, so they outlive the window, and the Agents pane attaches a tmux client inside the embedded terminal. State comes from `tmux list-panes` once a second: working while output is under 3 s old, "new output" when it changed since you last looked, exited, or ended when tmux no longer has it. Sessions are stored as kind "agent"; the old chat sessions (kind "session") are left unused. Gone with the chat view: the transcript, the model/effort/mode pickers, the daemon's session runner, the model list fetch and the Anthropic key. Not tracked yet: tokens and cost of terminal agents (they would come from the agents' own session logs).
