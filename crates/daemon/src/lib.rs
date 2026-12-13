//! The background service: syncs connectors into the Store and runs commands
//! the window leaves there. The Store is the only channel between the two.

use std::fs::File;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};
use tm2_connectors::{Res, github::GitHub};
use tm2_core::{Action, Sent, Status, Store, action::send_pending, data_dir, now};

const SYNC_EVERY: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(250);

pub fn run() -> Res<()> {
    std::fs::create_dir_all(data_dir())?;
    let lock = File::create(data_dir().join("daemon.lock"))?;
    if lock.try_lock().is_err() {
        return Ok(()); // another daemon is already running
    }
    let store = Store::open_default()?;
    // A daemon that died mid-call leaves its activity behind.
    for id in store.ids("activity").unwrap_or_default() {
        store.remove("activity", &id).ok();
    }
    let built = binary_time();
    // Agent runs take minutes, so they get their own thread and never hold up syncing or sending.
    std::thread::spawn(triage_loop);
    loop {
        send_reviews(&store); // anything left pending by an earlier run
        let busy = Busy::new(&store, "sync", "Syncing with GitHub");
        let error = sync(&store).err().map(|e| e.to_string());
        drop(busy);
        store.save("status", "github", &Status { at: now(), error })?;

        // Nothing seen yet, so the first tick also handles what was asked while the sync ran.
        let mut seen = None;
        let every = load_config()
            .and_then(|c| c.sync.every_seconds)
            .map_or(SYNC_EVERY, |s| Duration::from_secs(s.max(10)));
        let next = Instant::now() + every;
        while Instant::now() < next {
            sleep(TICK);
            if binary_time() != built {
                return Ok(()); // tm2 was rebuilt or updated; the next launch starts the new one
            }
            let version = Some(store.version()?);
            if version != seen {
                seen = version;
                // The window asked for a pull request's comments.
                if let Some(url) = store.get("command", "threads")? {
                    store.remove("command", "threads")?;
                    fetch_threads(&store, &url);
                }
                // A sent review changes the queue, so sync right after it.
                if send_reviews(&store) || store.get("command", "sync")?.is_some() {
                    store.remove("command", "sync")?;
                    break;
                }
            }
        }
    }
}

/// Stores a pull request's review threads, or the reason they could not be fetched.
fn fetch_threads(store: &Store, url: &str) {
    let pr = store.get("pr", url).ok().flatten();
    let Some(pr) = pr.and_then(|p| serde_json::from_str::<tm2_core::Pr>(&p).ok()) else {
        return;
    };
    let _busy = Busy::new(store, "threads", "Fetching comments from GitHub");
    let fetched = GitHub::new().and_then(|github| github.threads(&pr.repo, pr.number));
    let threads = match fetched {
        Ok(threads) => tm2_core::Threads {
            error: None,
            threads,
        },
        Err(error) => tm2_core::Threads {
            error: Some(error.to_string()),
            threads: Vec::new(),
        },
    };
    store.save("threads", url, &threads).ok();
}

fn binary_time() -> Option<SystemTime> {
    std::fs::metadata(std::env::current_exe().ok()?)
        .ok()?
        .modified()
        .ok()
}

/// Sends pending review actions. Returns whether any were handled.
fn send_reviews(store: &Store) -> bool {
    let pending = |a: &Action| a.state == Sent::Pending;
    if !store
        .load("action")
        .is_ok_and(|all: Vec<Action>| all.iter().any(pending))
    {
        return false;
    }
    let _busy = Busy::new(store, "send", "Sending your review to GitHub");
    // An approval without a note takes the configured stamp text.
    if let Some(body) = load_config()
        .and_then(|c| c.review.stamp_body)
        .filter(|b| !b.is_empty())
    {
        for mut action in store.load::<Action>("action").unwrap_or_default() {
            if pending(&action)
                && action.verb == tm2_core::action::Verb::Approve
                && action.body.is_empty()
            {
                action.body = body.clone();
                store.save("action", &action.key(), &action).ok();
            }
        }
    }
    match GitHub::new().and_then(|github| send_pending(store, &github)) {
        Ok(handled) => {
            let failed =
                |a: &Action| matches!(a.state, Sent::Failed(_)) && now().saturating_sub(a.at) < 120;
            for action in store
                .load::<Action>("action")
                .unwrap_or_default()
                .iter()
                .filter(|a| failed(a))
            {
                notify(
                    "Review not sent",
                    &format!("{} #{}", action.repo, action.number),
                );
            }
            handled > 0
        }
        Err(error) => {
            // No client at all (not signed in, gh missing): every pending action fails visibly.
            for mut action in store.load::<Action>("action").unwrap_or_default() {
                if pending(&action) {
                    action.state = Sent::Failed(error.to_string());
                    store.save("action", &action.key(), &action).ok();
                }
            }
            true
        }
    }
}

fn sync(store: &Store) -> Res<()> {
    let github = GitHub::new()?;
    let prs = github.review_requests(&team(store, &github))?;
    store.tx(|| {
        for pr in &prs {
            store.save("pr", &pr.url, pr)?;
        }
        for gone in store.ids("pr")? {
            if !prs.iter().any(|pr| pr.url == gone) {
                for kind in [
                    "pr",
                    "diff",
                    "diff_sha",
                    "dismissed",
                    "triage",
                    "review",
                    "threads",
                ] {
                    store.remove(kind, &gone)?;
                }
            }
        }
        for action in store.load::<Action>("action")? {
            if !prs.iter().any(|pr| pr.url == action.url) {
                store.remove("action", &action.key())?;
            }
        }
        Ok(())
    })?;
    for pr in &prs {
        if store.get("diff_sha", &pr.url)?.as_deref() != Some(&pr.sha) {
            let diff = github.diff(pr)?;
            store.tx(|| {
                store.put("diff", &pr.url, &diff)?;
                store.put("diff_sha", &pr.url, &pr.sha)
            })?;
        }
    }
    avatars(store, &github, &prs);
    Ok(())
}

/// The user's teammates, refetched once a day. An empty list when GitHub will not say.
fn team(store: &Store, github: &GitHub) -> Vec<String> {
    let fresh = |at: &u64| now().saturating_sub(*at) < 86400;
    let stored = store.get("team", "members").ok().flatten();
    let stored: Option<(u64, Vec<String>)> = stored.and_then(|s| serde_json::from_str(&s).ok());
    if let Some((_, members)) = stored.as_ref().filter(|(at, _)| fresh(at)) {
        return members.clone();
    }
    match github.team() {
        Ok(members) => {
            store.save("team", "members", &(now(), &members)).ok();
            members
        }
        Err(_) => stored.map(|(_, members)| members).unwrap_or_default(),
    }
}

/// Side of the stored avatar squares, twice the size they are drawn at.
pub const AVATAR: u32 = 52;

/// Fetches each author's picture once and stores it decoded, so the window never decodes images.
fn avatars(store: &Store, github: &GitHub, prs: &[tm2_core::Pr]) {
    let dir = data_dir().join("avatars");
    std::fs::create_dir_all(&dir).ok();
    for pr in prs {
        if store.get("avatar", &pr.author).ok().flatten().is_some() {
            continue;
        }
        let Ok(image) = github
            .avatar(&pr.author)
            .map_err(|_| ())
            .and_then(|bytes| image::load_from_memory(&bytes).map_err(|_| ()))
        else {
            continue; // tried again on the next sync
        };
        let small = image
            .resize_exact(AVATAR, AVATAR, image::imageops::FilterType::Triangle)
            .to_rgba8();
        if std::fs::write(dir.join(&pr.author), small.as_raw()).is_ok() {
            // The record tells the window the file is ready.
            store.put("avatar", &pr.author, "").ok();
        }
    }
}

/// Pull requests reviewed by agents per pass, to keep spending gradual.
const TRIAGE_PER_PASS: usize = 2;

/// Whether the config allows system notifications; refreshed whenever the config is read.
static NOTIFY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The Slack member to message with each notification, when the config names one.
static SLACK_USER: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn load_config() -> Option<tm2_runners::Config> {
    let config = tm2_runners::Config::load().ok()?;
    *SLACK_USER.lock().ok()? = config.notifications.slack_user.clone();
    NOTIFY.store(
        config.notifications.enabled != Some(false),
        std::sync::atomic::Ordering::Relaxed,
    );
    Some(config)
}

fn triage_loop() {
    let Ok(store) = Store::open_default() else {
        return;
    };
    loop {
        if let Some(config) = load_config().filter(|c| c.review.agents != Some(false)) {
            triage_pass(&store, &config);
        }
        sleep(Duration::from_secs(30));
    }
}

/// Runs the review agent, then the brief, for pull requests whose current commit has neither.
fn triage_pass(store: &Store, config: &tm2_runners::Config) {
    use tm2_core::triage::{Triage, brief_prompt, parse, review_prompt};
    use tm2_core::{Verb, diff};
    let mut done = 0;
    for pr in store.load::<tm2_core::Pr>("pr").unwrap_or_default() {
        let stored = store.get("triage", &pr.url).ok().flatten();
        let stored: Option<Triage> = stored.and_then(|s| serde_json::from_str(&s).ok());
        let ready = store.get("diff_sha", &pr.url).ok().flatten().as_deref() == Some(&pr.sha);
        if done == config.review.per_pass.unwrap_or(TRIAGE_PER_PASS)
            || !ready
            || stored.is_some_and(|t| t.sha == pr.sha)
        {
            continue;
        }
        let Some(text) = store
            .get("diff", &pr.url)
            .ok()
            .flatten()
            .filter(|t| !t.starts_with(diff::UNAVAILABLE))
        else {
            continue;
        };
        let diff = diff::Diff::parse(text);
        done += 1;
        let ask = |profile: &str, workflow: &str, prompt: String| {
            let doing = if workflow == "brief" {
                "Writing a brief for"
            } else {
                "Reviewing"
            };
            let _busy = Busy::new(
                store,
                &pr.url,
                &format!("{doing} {} #{} ({profile})", pr.repo, pr.number),
            );
            let tags = [
                ("feature", "reviews"),
                ("workflow", workflow),
                ("pr", pr.url.as_str()),
            ];
            let request = tm2_runners::Request {
                profile,
                prompt: &prompt,
                cwd: None,
                tags: &tags,
                sandboxed: true,
                resume: None,
                autonomous: false,
                tools: &[],
                progress: None,
            };
            tm2_runners::run(store, config, &request)
                .map(|out| out.text)
                .map_err(|e| e.to_string())
        };
        match ask("review", "triage", review_prompt(&pr, &diff))
            .and_then(|answer| parse(&answer, &pr.sha))
        {
            Ok((triage, mut review)) => {
                let subject = format!("{} #{}", pr.repo, pr.number);
                let decided = format!(
                    "Triaged as {} ({}), verdict {}",
                    triage.attention, triage.kind, triage.verdict
                );
                tm2_core::audit(store, "review", &decided, &subject, &triage.why);
                review.brief = ask("brief", "brief", brief_prompt(&pr, &diff)).unwrap_or_default();
                if triage.attention != "stamp" {
                    notify(
                        "Review needs you",
                        &format!("{} #{}: {}", pr.repo, pr.number, pr.title),
                    );
                }
                let saved = store.tx(|| {
                    store.save("review", &pr.url, &review)?;
                    store.save("triage", &pr.url, &triage)
                });
                if saved.is_ok()
                    && config.review.auto_stamp
                    && triage.attention == "stamp"
                    && !pr.draft
                    // shortcut: checked once, when the agents finish; a pull request whose CI passes later is not approved then. Recheck on each sync if that matters.
                    && (config.review.auto_stamp_ci == Some(false)
                        || pr.checks.as_deref() == Some("SUCCESS"))
                    && (config.review.auto_stamp_team != Some(true) || pr.team)
                {
                    // Goes through the same pending-action path as a manual approval, so it cannot double up.
                    let stamp = Action {
                        verb: Verb::Approve,
                        url: pr.url.clone(),
                        repo: pr.repo.clone(),
                        number: pr.number,
                        sha: pr.sha.clone(),
                        body: String::new(),
                        comments: Vec::new(),
                        state: Sent::Pending,
                        at: now(),
                    };
                    store.save("action", &stamp.key(), &stamp).ok();
                    tm2_core::audit(
                        store,
                        "tm2",
                        "Approved automatically",
                        &subject,
                        &triage.why,
                    );
                    notify(
                        "Approved automatically",
                        &format!("{subject}: {}", pr.title),
                    );
                }
            }
            // Out of budget is not the pull request's fault: leave it to be tried again.
            Err(error) if error.starts_with("The daily budget") => return,
            // Any other failure is kept for this commit, so a broken setup cannot spend in a loop.
            Err(error) => {
                tm2_core::audit(
                    store,
                    "review",
                    "Review failed",
                    &format!("{} #{}", pr.repo, pr.number),
                    &error,
                );
                let failed = Triage {
                    sha: pr.sha.clone(),
                    error: Some(error),
                    ..Triage::default()
                };
                store.save("triage", &pr.url, &failed).ok();
            }
        }
    }
}

/// Shows a system notification. Text is passed as arguments, never spliced into a script,
/// because titles come from pull requests written by others.
fn notify(title: &str, body: &str) {
    if !NOTIFY.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut command = if cfg!(target_os = "macos") {
        let mut osascript = std::process::Command::new("osascript");
        osascript.args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "-e",
            "end run",
        ]);
        osascript
    } else {
        std::process::Command::new("notify-send")
    };
    command.args([title, body]).status().ok();
    // The token is read once; a missing token just means no Slack messages.
    static TOKEN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let user = SLACK_USER.lock().ok().and_then(|u| u.clone());
    if let (Some(user), Some(token)) = (
        user,
        TOKEN.get_or_init(|| tm2_runners::secret("slack").ok()),
    ) {
        tm2_connectors::slack::dm(token, &user, &format!("*{title}*\n{body}")).ok();
    }
}

/// Marks an outside call as in progress for as long as it lives, so the window can show it.
struct Busy<'a>(&'a Store, String);

impl<'a> Busy<'a> {
    fn new(store: &'a Store, id: &str, label: &str) -> Self {
        store.save("activity", id, &label).ok();
        Self(store, id.to_owned())
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.remove("activity", &self.1).ok();
    }
}
