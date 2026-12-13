pub mod action;
pub mod diff;
pub mod triage;

pub use action::{Action, Reviewer, Sent, Verb};

pub type Res<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

use rusqlite::{Connection, OptionalExtension, Result, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};

/// Applied in order; `PRAGMA user_version` records how many have run.
const MIGRATIONS: &[&str] = &["CREATE TABLE records (
        kind TEXT NOT NULL,
        id TEXT NOT NULL,
        data TEXT NOT NULL,
        updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
        PRIMARY KEY (kind, id)
    ) WITHOUT ROWID"];

/// A pull request as the review queue needs it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Pr {
    pub url: String,
    /// "owner/name"
    pub repo: String,
    pub number: u32,
    pub title: String,
    /// The description, cut to a few thousand characters.
    pub body: String,
    pub author: String,
    pub head: String,
    pub base: String,
    /// Head commit; the stored diff is refetched when it changes.
    pub sha: String,
    pub additions: u32,
    pub deletions: u32,
    pub files: u32,
    pub draft: bool,
    /// GitHub's review decision, such as "APPROVED".
    pub decision: Option<String>,
    /// Rolled-up check state, such as "FAILURE".
    pub checks: Option<String>,
    /// Unix time the signed-in user, or a team of theirs, was last asked to review.
    pub waiting: u64,
    /// The author is on one of the signed-in user's teams.
    pub team: bool,
    /// Each reviewer's latest review as (login, state), the author's own left out.
    pub reviews: Vec<(String, String)>,
    /// People and teams asked who have not reviewed yet.
    pub requested: Vec<String>,
    /// Review threads: all of them, then the unresolved and resolved among the first 50.
    pub threads: u32,
    pub open: u32,
    pub resolved: u32,
    /// Comments across the first 50 threads.
    pub comments: u32,
}

/// Seconds since 1970 for a UTC timestamp like "2026-12-13T15:57:50Z". 0 when it does not parse.
pub fn unix(iso: &str) -> u64 {
    let part = |range: std::ops::Range<usize>| iso.get(range).and_then(|s| s.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d)) = (part(0..4), part(5..7), part(8..10)) else {
        return 0;
    };
    let (Some(h), Some(min), Some(sec)) = (part(11..13), part(14..16), part(17..19)) else {
        return 0;
    };
    // Days from the civil date, after Howard Hinnant's algorithm.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let day_of_era = (y - era * 400) * 365 + (y - era * 400) / 4 - (y - era * 400) / 100
        + (153 * ((m + 9) % 12) + 2) / 5
        + d
        - 1;
    let days = era * 146097 + day_of_era - 719468;
    (days * 86400 + h * 3600 + min * 60 + sec).max(0) as u64
}

/// Outcome of a connector's latest sync.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Status {
    /// Unix time of the latest attempt, 0 before the first.
    pub at: u64,
    pub error: Option<String>,
}

/// One model invocation by any runner. Every invocation is recorded, failed ones too.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Run {
    pub profile: String,
    /// "claude", "codex", "pi", "opencode" or "api".
    pub runner: String,
    pub model: String,
    /// What the run was for, such as ("feature", "reviews") or ("pr", url).
    pub tags: Vec<(String, String)>,
    /// Input tokens that were not read from a cache.
    pub input: u64,
    /// Input tokens read from a cache.
    pub cached: u64,
    pub output: u64,
    /// US dollars. None when the runner reported no cost and no price is configured.
    pub cost: Option<f64>,
    pub started: u64,
    pub ms: u64,
    pub error: Option<String>,
}

/// One line of the audit log: something an agent decided or tm2 did on its own or on request.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Event {
    pub at: u64,
    /// Who did it: "you", "tm2", or the profile of the agent that decided.
    pub actor: String,
    /// What happened, as a short phrase such as "Approved automatically".
    pub what: String,
    /// What it happened to, such as "PostHog/posthog #123".
    pub subject: String,
    pub detail: String,
}

/// Appends to the audit log. Entries are never changed or removed by tm2.
pub fn audit(store: &Store, actor: &str, what: &str, subject: &str, detail: &str) {
    let event = Event {
        at: now(),
        actor: actor.into(),
        what: what.into(),
        subject: subject.into(),
        detail: detail.into(),
    };
    // Time first so ids sort by age; nanoseconds keep two entries in one second apart.
    let nanos = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    store.save("audit", &format!("{nanos:032x}"), &event).ok();
}

/// A pull request's review threads on GitHub as last fetched, or why they could not be.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Threads {
    pub error: Option<String>,
    pub threads: Vec<Thread>,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Thread {
    pub path: String,
    pub line: u32,
    pub resolved: bool,
    /// Each comment as (author, text), oldest first.
    pub comments: Vec<(String, String)>,
}

/// A coding agent running in a terminal, in a folder. The terminal itself lives in tmux,
/// so it outlives the window; this is what tm2 remembers about it.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Session {
    pub id: String,
    /// The agent's command, such as "claude" or "codex".
    pub profile: String,
    pub cwd: String,
    /// The first message, or the folder when there was none.
    pub title: String,
    pub created: u64,
    /// When the user last looked at it, to tell new output from seen output.
    pub seen: u64,
    /// Why tmux could not start it.
    pub error: Option<String>,
    /// The branch, when the folder is a git worktree other than the repository's main one.
    pub worktree: Option<String>,
}

/// Usage totalled for one profile and model.
#[derive(Clone, Default, Debug)]
pub struct Usage {
    pub profile: String,
    pub model: String,
    pub runs: u32,
    pub failed: u32,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub cost: f64,
    /// Successful runs with no known cost, so the cost column undercounts by these.
    pub unpriced: u32,
    /// Cost of the runs started today (UTC).
    pub today: f64,
}

/// Totals per profile and model, sorted by name.
pub fn usage(runs: impl IntoIterator<Item = Run>) -> Vec<Usage> {
    usage_by(runs, |run| (run.profile.clone(), run.model.clone()))
}

/// The value of one of a run's tags, or "untagged".
pub fn tag<'a>(run: &'a Run, name: &str) -> &'a str {
    run.tags
        .iter()
        .find(|(k, _)| k == name)
        .map_or("untagged", |(_, v)| v)
}

/// Totals per key, sorted by key. The key's two parts land in `profile` and `model`.
pub fn usage_by(
    runs: impl IntoIterator<Item = Run>,
    key: impl Fn(&Run) -> (String, String),
) -> Vec<Usage> {
    let today = now() - now() % 86400;
    let mut totals = std::collections::BTreeMap::<(String, String), Usage>::new();
    for run in runs {
        let total = totals.entry(key(&run)).or_default();
        total.runs += 1;
        total.failed += run.error.is_some() as u32;
        total.input += run.input;
        total.cached += run.cached;
        total.output += run.output;
        total.cost += run.cost.unwrap_or(0.);
        total.unpriced += (run.cost.is_none() && run.error.is_none()) as u32;
        if run.started >= today {
            total.today += run.cost.unwrap_or(0.);
        }
    }
    let named = |((profile, model), total): ((String, String), Usage)| Usage {
        profile,
        model,
        ..total
    };
    totals.into_iter().map(named).collect()
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let db = Connection::open(path)?;
        // WAL lets the window read while the daemon writes.
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let done: u32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(done as usize) {
            db.execute_batch(&format!(
                "BEGIN; {sql}; PRAGMA user_version = {}; COMMIT;",
                i + 1
            ))?;
        }
        Ok(Self { db })
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&data_dir().join("tm2.db"))
    }

    /// Writes nothing when the stored data is already equal, so readers are not woken.
    pub fn put(&self, kind: &str, id: &str, data: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO records (kind, id, data) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET data = ?3, updated_at = unixepoch() WHERE data IS NOT ?3",
            params![kind, id, data],
        )?;
        Ok(())
    }

    pub fn get(&self, kind: &str, id: &str) -> Result<Option<String>> {
        self.db
            .query_row(
                "SELECT data FROM records WHERE kind = ?1 AND id = ?2",
                [kind, id],
                |r| r.get(0),
            )
            .optional()
    }

    pub fn remove(&self, kind: &str, id: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM records WHERE kind = ?1 AND id = ?2",
            [kind, id],
        )?;
        Ok(())
    }

    pub fn ids(&self, kind: &str) -> Result<Vec<String>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id FROM records WHERE kind = ?1")?;
        query.query_map([kind], |r| r.get(0))?.collect()
    }

    pub fn save<T: Serialize>(&self, kind: &str, id: &str, value: &T) -> Result<()> {
        self.put(kind, id, &serde_json::to_string(value).unwrap_or_default())
    }

    /// Every record of a kind, parsed. Records that no longer parse are skipped.
    pub fn load<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>> {
        let mut query = self
            .db
            .prepare_cached("SELECT data FROM records WHERE kind = ?1")?;
        let mut rows = query.query([kind])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            if let Ok(value) = serde_json::from_str(row.get_ref(0)?.as_str().unwrap_or("")) {
                out.push(value);
            }
        }
        Ok(out)
    }

    /// Every record of a kind with its id, parsed. Records that no longer parse are skipped.
    pub fn load_keyed<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<(String, T)>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id, data FROM records WHERE kind = ?1")?;
        let mut rows = query.query([kind])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            if let Ok(value) = serde_json::from_str(row.get_ref(1)?.as_str().unwrap_or("")) {
                out.push((row.get(0)?, value));
            }
        }
        Ok(out)
    }

    /// Changes whenever another connection commits. Cheap enough to poll.
    pub fn version(&self) -> Result<i64> {
        self.db
            .pragma_query_value(None, "data_version", |r| r.get(0))
    }

    pub fn tx<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let out = work();
        self.db
            .execute_batch(if out.is_ok() { "COMMIT" } else { "ROLLBACK" })?;
        out
    }
}

pub fn config_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    std::env::var_os("XDG_CONFIG_HOME")
        .map_or(home.join(".config"), PathBuf::from)
        .join("tm2")
}

pub fn data_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/tm2")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map_or(home.join(".local/share"), PathBuf::from)
            .join("tm2")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utc_timestamps() {
        assert_eq!(unix("1970-01-01T00:00:00Z"), 0);
        assert_eq!(unix("2026-12-13T15:57:50Z"), 1797177470);
        assert_eq!(unix("2024-02-29T23:59:59Z"), 1709251199);
        assert_eq!(unix("soon"), 0);
    }

    #[test]
    fn records_survive_reopen_and_readers_see_only_real_changes() {
        let path = std::env::temp_dir().join(format!("tm2-test-{}.db", std::process::id()));
        std::fs::remove_file(&path).ok();
        let store = Store::open(&path).unwrap();
        let reader = Store::open(&path).unwrap();
        store.put("pr", "a", "{}").unwrap();
        store.put("job", "a", "{}").unwrap();
        let seen = reader.version().unwrap();
        store.put("pr", "a", "{}").unwrap();
        assert_eq!(
            reader.version().unwrap(),
            seen,
            "equal put must not wake readers"
        );
        store.put("pr", "a", "{\"n\":1}").unwrap();
        assert_ne!(reader.version().unwrap(), seen);
        drop((store, reader));

        let store = Store::open(&path).unwrap();
        assert_eq!(store.ids("pr").unwrap(), ["a"]);
        assert_eq!(store.get("pr", "a").unwrap().as_deref(), Some("{\"n\":1}"));
        assert_eq!(store.get("idea", "a").unwrap(), None);
        store.remove("pr", "a").unwrap();
        assert!(store.ids("pr").unwrap().is_empty());
        assert!(
            store
                .tx(|| store.put("pr", "b", "{}").and(store.get("x", "y")))
                .is_ok()
        );
        assert_eq!(store.ids("pr").unwrap(), ["b"]);
        std::fs::remove_file(&path).ok();
    }
}
