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
    /// What the feeds reported, newest first.
    Items(Vec<tm2_core::Item>),
    /// Autonomous jobs, newest first.
    Jobs(Vec<tm2_core::Job>),
    /// The user's own open pull requests, most urgent first.
    Mine(Vec<Pr>),
    /// The newest audit log entries, newest first.
    Audit(Vec<tm2_core::Event>),
    /// Agent sessions, newest first.
    Sessions(Vec<tm2_core::Session>),
    /// Usage totals per profile and model.
    Usage(Vec<tm2_core::Usage>, Vec<tm2_core::Usage>),
    /// The Trunk merge queue as last read.
    Queue(tm2_core::Queue),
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
    Session(Box<tm2_core::Session>),
    DeleteSession(String),
    /// Store a new or changed job; the daemon runs it while its state is "running".
    Job(Box<tm2_core::Job>),
    DeleteJob(String),
    /// Store a changed feed item, such as one now read.
    Item(Box<tm2_core::Item>),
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
                // shortcut: every job's stage outputs are loaded; load only the open one when there are hundreds.
                let mut jobs: Vec<tm2_core::Job> = store.load("job").unwrap_or_default();
                jobs.sort_by_key(|j| std::cmp::Reverse(j.created));
                send.send(Update::Jobs(jobs)).ok();
                // shortcut: reads every item to show the newest 500; prune old read items once there are thousands.
                let mut items: Vec<tm2_core::Item> = store.load("item").unwrap_or_default();
                items.sort_by_key(|i| std::cmp::Reverse(i.at));
                items.truncate(500);
                send.send(Update::Items(items)).ok();
                let mut mine: Vec<Pr> = store.load("mine").unwrap_or_default();
                mine.sort_by_key(|pr| (crate::inbox::needs(pr).is_none(), pr.waiting));
                send.send(Update::Mine(mine)).ok();
                // shortcut: reads the whole log to show the newest 500; query by id range once it is large.
                let mut log: Vec<tm2_core::Event> = store.load("audit").unwrap_or_default();
                log.sort_by_key(|e| std::cmp::Reverse(e.at));
                log.truncate(500);
                send.send(Update::Audit(log)).ok();
                // shortcut: every session's full transcript is loaded; load only the open one when there are hundreds.
                let mut sessions: Vec<tm2_core::Session> =
                    store.load("session").unwrap_or_default();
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
                let queue = store
                    .get("queue", "trunk")
                    .ok()
                    .flatten()
                    .and_then(|s| serde_json::from_str(&s).ok());
                send.send(Update::Queue(queue.unwrap_or_default())).ok();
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
                    Ok(Ask::Session(session)) => {
                        store.save("session", &session.id, &*session).ok();
                        continue;
                    }
                    Ok(Ask::Job(job)) => {
                        let subject = job.request.lines().next().unwrap_or("");
                        tm2_core::audit(
                            &store,
                            "you",
                            &format!("Set job to {}", job.state),
                            subject,
                            &job.repo,
                        );
                        store.save("job", &job.id, &*job).ok();
                        continue;
                    }
                    Ok(Ask::Item(item)) => {
                        store.save("item", &item.id, &*item).ok();
                        continue;
                    }
                    Ok(Ask::DeleteJob(id)) => {
                        tm2_core::audit(&store, "you", "Deleted a job", &id, "");
                        let job = store.get("job", &id).ok().flatten();
                        let job = job.and_then(|j| serde_json::from_str::<tm2_core::Job>(&j).ok());
                        store.remove("job", &id).ok();
                        if let Some(job) = job.filter(|j| !j.worktree.is_empty()) {
                            // Off this thread: removing a large checkout takes a while.
                            std::thread::spawn(move || remove_worktree(&job));
                        }
                        continue;
                    }
                    Ok(Ask::DeleteSession(id)) => {
                        store.remove("session", &id).ok();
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

/// Removes a deleted job's worktree and logs the outcome. Git refuses when it holds uncommitted changes, which is what keeps them.
fn remove_worktree(job: &tm2_core::Job) {
    let run = std::process::Command::new("git")
        .args(["-C", &job.repo, "worktree", "remove", &job.worktree])
        .output();
    let (what, detail) = match run {
        Ok(out) if out.status.success() => ("Removed a job's worktree", String::new()),
        Ok(out) => (
            "Kept a job's worktree",
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ),
        Err(e) => ("Kept a job's worktree", e.to_string()),
    };
    if let Ok(store) = tm2_core::Store::open_default() {
        tm2_core::audit(&store, "tm2", what, &job.worktree, &detail);
    }
}
