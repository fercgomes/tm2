//! All Store access for the window happens on this thread, never in a frame.

use eframe::egui::Context;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;
use tm2_core::diff::{Diff, UNAVAILABLE};
use tm2_core::triage::{Review, Triage};
use tm2_core::{Action, Pr, Status, Store};

pub enum Update {
    Prs(Vec<Pr>),
    Status(Status),
    Actions(Vec<Action>),
    /// The agents' verdict per pull request URL.
    Triage(Vec<(String, Triage)>),
    /// The agents' full review of the pull request on screen.
    Review(String, Review),
    /// The review threads on the pull request on screen, as GitHub has them.
    Threads(String, tm2_core::Threads),
    /// Outside calls the daemon is making right now, as short labels.
    Activity(Vec<String>),
    /// The newest audit log entries, newest first.
    Audit(Vec<tm2_core::Event>),
    /// Agent sessions, newest first.
    Sessions(Vec<tm2_core::Session>),
    /// What tmux says about each agent's terminal.
    Panes(Vec<crate::tmux::Pane>),
    /// Usage totals per profile and model, and per feature and profile.
    Usage(Vec<tm2_core::Usage>, Vec<tm2_core::Usage>),
    /// Git repositories found under the home folder, for choosing where an agent works.
    Repos(Vec<String>),
    /// URLs of pull requests the user has hidden.
    Dismissed(Vec<String>),
    /// An author's picture as raw RGBA, square.
    Avatar(String, Vec<u8>),
    /// A pull request's diff, or the reason there is none to show.
    Diff(String, Result<Diff, String>),
}

pub enum Ask {
    /// The pull request whose diff the window shows, by URL.
    Diff(Option<String>),
    Sync,
    /// Write something the user did to the audit log: what, and its detail.
    Note(String, String),
    /// Fetch a pull request's review threads from GitHub, by URL.
    Threads(String),
    /// Record a review action for the daemon to send.
    Act(Action),
    /// Drop an action by key.
    Discard(String),
    /// Throw away the agents' review of a pull request so the daemon makes a new one.
    Rereview(String),
    /// Store a new or changed agent session; the daemon answers its waiting message.
    /// Start an agent in tmux with its first message, and remember it.
    /// With a branch, the agent works in a new worktree of the folder's repository on that branch.
    Session(Box<tm2_core::Session>, String, Option<String>),
    /// Store a changed agent session: seen output, or a new name.
    Seen(Box<tm2_core::Session>),
    DeleteSession(String),
    /// Hide a pull request from the queue, or show it again.
    Dismiss(String, bool),
}

pub struct Loader {
    pub updates: Receiver<Update>,
    pub asks: Sender<Ask>,
}

pub fn start(ctx: Context, mut want: Option<String>) -> Loader {
    let (send, updates) = channel();
    let (asks, asked) = channel();
    // tmux is asked about the agents' terminals once a second, and the window hears only of changes.
    let (panes, wake) = (send.clone(), ctx.clone());
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            let now = crate::tmux::list();
            if last.as_ref() != Some(&now) {
                if panes.send(Update::Panes(now.clone())).is_err() {
                    return;
                }
                wake.request_repaint();
                last = Some(now);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    std::thread::spawn(move || {
        let Ok(store) = Store::open_default() else {
            return;
        };
        let mut seen = None;
        let mut shown_sha = None;
        let mut daemon_started = false;
        let mut sent_avatars = std::collections::HashSet::new();
        send.send(Update::Repos(repos())).ok();
        loop {
            let version = store.version().ok();
            if version != seen {
                seen = version;
                let prs: Vec<Pr> = store.load("pr").unwrap_or_default();
                send.send(Update::Activity(store.load("activity").unwrap_or_default()))
                    .ok();
                // shortcut: reads the whole log to show the newest 500; query by id range once it is large.
                let mut log: Vec<tm2_core::Event> = store.load("audit").unwrap_or_default();
                log.sort_by_key(|e| std::cmp::Reverse(e.at));
                log.truncate(500);
                send.send(Update::Audit(log)).ok();
                let mut sessions: Vec<tm2_core::Session> = store.load("agent").unwrap_or_default();
                sessions.sort_by_key(|s| std::cmp::Reverse(s.created));
                send.send(Update::Sessions(sessions)).ok();
                // Each picture is sent once, when its file is ready.
                for pr in &prs {
                    let ready = store.get("avatar", &pr.author).ok().flatten().is_some();
                    if ready && !sent_avatars.contains(&pr.author) {
                        let file = tm2_core::data_dir().join("avatars").join(&pr.author);
                        if let Ok(pixels) = std::fs::read(file) {
                            sent_avatars.insert(pr.author.clone());
                            send.send(Update::Avatar(pr.author.clone(), pixels)).ok();
                        }
                    }
                }
                sent_avatars.retain(|login| prs.iter().any(|pr| &pr.author == login));
                send.send(Update::Dismissed(
                    store.ids("dismissed").unwrap_or_default(),
                ))
                .ok();
                let status = store.get("status", "github").ok().flatten();
                let status = status.and_then(|s| serde_json::from_str(&s).ok());
                send.send(Update::Prs(prs)).ok();
                send.send(Update::Status(status.unwrap_or_default())).ok();
                send.send(Update::Actions(store.load("action").unwrap_or_default()))
                    .ok();
                // shortcut: totals every stored run on each change; keep running totals once runs number in the thousands.
                let runs = store.load::<tm2_core::Run>("run").unwrap_or_default();
                let by_feature = tm2_core::usage_by(runs.iter().cloned(), |r| {
                    (tm2_core::tag(r, "feature").to_owned(), r.profile.clone())
                });
                send.send(Update::Usage(tm2_core::usage(runs), by_feature))
                    .ok();
                send.send(Update::Triage(
                    store.load_keyed("triage").unwrap_or_default(),
                ))
                .ok();
                // The open pull request's review is small next to its diff, so it is simply resent.
                if let Some(url) = &want {
                    let review = store.get("review", url).ok().flatten();
                    if let Some(review) = review.and_then(|s| serde_json::from_str(&s).ok()) {
                        send.send(Update::Review(url.clone(), review)).ok();
                    }
                    let threads = store.get("threads", url).ok().flatten();
                    if let Some(threads) = threads.and_then(|s| serde_json::from_str(&s).ok()) {
                        send.send(Update::Threads(url.clone(), threads)).ok();
                    }
                }
            }
            if let Some(url) = &want {
                let sha = store.get("diff_sha", url).ok().flatten();
                if sha.is_some()
                    && sha != shown_sha
                    && let Ok(Some(text)) = store.get("diff", url)
                {
                    let diff = match text.strip_prefix(UNAVAILABLE) {
                        Some(reason) => Err(reason.to_owned()),
                        None => Ok(Diff::parse(text)),
                    };
                    send.send(Update::Diff(url.clone(), diff)).ok();
                    shown_sha = sha;
                }
            }
            ctx.request_repaint();
            if !daemon_started {
                daemon_started = true;
                start_daemon();
            }
            // Wakes at once for the window's requests, otherwise checks the Store for news.
            loop {
                match asked.recv_timeout(Duration::from_millis(250)) {
                    Ok(Ask::Diff(url)) => {
                        want = url;
                        shown_sha = None;
                        seen = None; // resend the review for the new selection
                    }
                    Ok(Ask::Threads(url)) => {
                        // What is stored is from an earlier look; drop it so the fresh answer is the one shown.
                        store.remove("threads", &url).ok();
                        store.put("command", "threads", &url).ok();
                        continue;
                    }
                    Ok(Ask::Note(what, detail)) => {
                        tm2_core::audit(&store, "you", &what, "", &detail);
                        continue;
                    }
                    Ok(Ask::Sync) => {
                        store.put("command", "sync", "").ok();
                        continue;
                    }
                    // The window already shows these; they only need to reach the Store.
                    Ok(Ask::Act(action)) => {
                        let subject = format!("{} #{}", action.repo, action.number);
                        tm2_core::audit(
                            &store,
                            "you",
                            &format!("Asked to send {:?}", action.verb),
                            &subject,
                            &action.body,
                        );
                        store.save("action", &action.key(), &action).ok();
                        continue;
                    }
                    Ok(Ask::Dismiss(url, hide)) => {
                        tm2_core::audit(
                            &store,
                            "you",
                            if hide { "Dismissed" } else { "Restored" },
                            &url,
                            "",
                        );
                        if hide {
                            store.put("dismissed", &url, "").ok();
                        } else {
                            store.remove("dismissed", &url).ok();
                        }
                        continue;
                    }
                    Ok(Ask::Session(mut session, message, branch)) => {
                        let made = match branch {
                            Some(branch) => {
                                crate::tmux::worktree(&session.cwd, &branch, &session.id)
                                    .map(|path| session.cwd = path)
                            }
                            None => Ok(()),
                        };
                        session.worktree = crate::tmux::branch_if_worktree(&session.cwd);
                        let started = made.and_then(|()| {
                            crate::tmux::start(
                                &session.id,
                                &session.profile,
                                &session.cwd,
                                &message,
                            )
                        });
                        let what = if let Err(error) = started {
                            session.error = Some(error);
                            "Could not start an agent"
                        } else {
                            "Started an agent"
                        };
                        tm2_core::audit(&store, "you", what, &session.cwd, &session.title);
                        store.save("agent", &session.id, &*session).ok();
                        continue;
                    }
                    Ok(Ask::Seen(session)) => {
                        store.save("agent", &session.id, &*session).ok();
                        continue;
                    }
                    Ok(Ask::DeleteSession(id)) => {
                        crate::tmux::kill(&id);
                        tm2_core::audit(&store, "you", "Closed an agent", &id, "");
                        store.remove("agent", &id).ok();
                        continue;
                    }
                    Ok(Ask::Rereview(url)) => {
                        store.remove("triage", &url).ok();
                        store.remove("review", &url).ok();
                        continue;
                    }
                    Ok(Ask::Discard(key)) => {
                        store.remove("action", &key).ok();
                        continue;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if store.version().ok() == seen {
                            continue;
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                break;
            }
        }
    });
    Loader { updates, asks }
}

/// Starts the daemon detached. It exits at once when one is already running.
fn start_daemon() {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let log = std::fs::File::options()
        .create(true)
        .append(true)
        .open(tm2_core::data_dir().join("daemon.log"));
    let child = Command::new(exe)
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log.map_or(Stdio::null(), Stdio::from))
        .process_group(0) // survives the window
        .spawn();
    if let Ok(mut child) = child {
        // Reaps the short-lived duplicate; a long-lived daemon outlives this thread's process.
        std::thread::spawn(move || child.wait());
    }
}

/// Git repositories up to three folders below the home folder, found once at start.
fn repos() -> Vec<String> {
    fn walk(dir: &std::path::Path, depth: u8, found: &mut Vec<String>) {
        if dir.join(".git").exists() {
            found.extend(dir.to_str().map(str::to_owned));
            return; // repositories inside repositories are not offered
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten().filter(|_| depth > 0) {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let skip = name.starts_with('.')
                || [
                    "Library",
                    "node_modules",
                    "target",
                    "Applications",
                    "Pictures",
                    "Music",
                    "Movies",
                ]
                .contains(&&*name);
            if !skip && entry.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&entry.path(), depth - 1, found);
            }
        }
    }
    let mut found = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        walk(std::path::Path::new(&home), 3, &mut found);
    }
    found.sort();
    found
}
