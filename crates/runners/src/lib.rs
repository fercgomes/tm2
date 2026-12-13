//! Runs a prompt through an agent or a model API and records the usage.
//! Callers name a profile; the config decides which runner and model serve it.

mod agents;
mod api;

use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;
use tm2_core::{Res, Run, Store, config_dir, now};

#[derive(Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    profiles: HashMap<String, Profile>,
    /// US dollars per million tokens, by model name.
    #[serde(default)]
    prices: HashMap<String, Price>,
    api: Option<api::Api>,
    #[serde(default)]
    budget: Budget,
    #[serde(default)]
    pub review: ReviewRules,
    #[serde(default)]
    pub notifications: Notifications,
    #[serde(default)]
    pub trunk: Trunk,
    #[serde(default)]
    pub sync: Sync,
}

#[derive(Deserialize, Default)]
pub struct ReviewRules {
    /// Approve a pull request on its own when the review agent marks it safe to stamp.
    #[serde(default)]
    pub auto_stamp: bool,
    /// Automatic approval waits for passing CI. On unless set to false.
    pub auto_stamp_ci: Option<bool>,
    /// Automatic approval is for teammates' pull requests only. Off unless set.
    pub auto_stamp_team: Option<bool>,
    /// Have agents triage and brief each pull request. On unless set to false.
    pub agents: Option<bool>,
    /// Pull requests reviewed by agents per 30-second pass. 2 unless set.
    pub per_pass: Option<usize>,
    /// Text posted with an approval that has no note of its own, such as a picture. None unless set.
    pub stamp_body: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct Trunk {
    /// A local checkout of the repository whose Trunk merge queue the Inbox shows.
    pub checkout: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct Sync {
    /// Seconds between syncs with GitHub. 60 unless set.
    pub every_seconds: Option<u64>,
}

#[derive(Deserialize, Default)]
pub struct Notifications {
    /// System notifications. On unless set to false.
    pub enabled: Option<bool>,
    /// Also send each notification as a Slack direct message to this member id (U...).
    /// The bot token is read from the system secret store, service "tm2", account "slack".
    pub slack_user: Option<String>,
}

#[derive(Deserialize, Default)]
struct Budget {
    /// US dollars per day across all runs. Runs are refused once it is reached.
    daily: Option<f64>,
    /// US dollars per day for one feature (the `feature` tag: reviews, agents, jobs, feeds, cli).
    #[serde(default)]
    features: HashMap<String, f64>,
}

#[derive(Deserialize, Clone)]
struct Profile {
    runner: String,
    model: Option<String>,
}

#[derive(Deserialize, Clone, Copy)]
struct Price {
    input: f64,
    output: f64,
    /// Price of cache-read input. Charged as normal input when absent.
    cached: Option<f64>,
}

impl Config {
    /// Reads `config.toml`. A missing file is an empty config.
    pub fn load() -> Res<Self> {
        match std::fs::read_to_string(config_dir().join("config.toml")) {
            Ok(text) => Ok(toml::from_str(&text)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// A name with no profile is taken as a runner with its default model,
    /// so `claude` and `codex` work before any config exists.
    fn profile(&self, name: &str) -> Profile {
        let bare = Profile {
            runner: name.into(),
            model: None,
        };
        self.profiles.get(name).cloned().unwrap_or(bare)
    }

    fn cost(&self, raw: &Raw) -> Option<f64> {
        let price = self.prices.get(raw.model.as_deref()?)?;
        let cached = price.cached.unwrap_or(price.input);
        let tokens = raw.input as f64 * price.input + raw.cached as f64 * cached;
        Some((tokens + raw.output as f64 * price.output) / 1e6)
    }
}

pub struct Request<'a> {
    pub profile: &'a str,
    pub prompt: &'a str,
    /// Where an agent works. Ignored by API runners.
    pub cwd: Option<&'a Path>,
    pub tags: &'a [(&'a str, &'a str)],
    /// For prompts that carry text written by others: the agent gets no tools,
    /// no settings of the user's and an empty folder, so the text cannot act.
    pub sandboxed: bool,
    /// Called with each thing the agent says or does while it works, for showing progress.
    pub progress: Option<&'a dyn Fn(&str)>,
    /// Tools the agent may use without asking, by the agent's own names. Claude only.
    pub tools: &'a [String],
    /// Let the agent do anything without asking. Only for jobs the user started as autonomous.
    pub autonomous: bool,
    /// Continue this earlier agent session, by the id a previous run returned.
    pub resume: Option<&'a str>,
}

/// The stages of a workflow, read from `~/.config/tm2/workflows/<name>.toml`.
#[derive(Deserialize)]
pub struct Workflow {
    pub stage: Vec<Stage>,
}

#[derive(Deserialize)]
pub struct Stage {
    pub name: String,
    pub profile: String,
    pub prompt: String,
    /// Pause for the user after this stage.
    #[serde(default)]
    pub gate: bool,
}

impl Workflow {
    pub fn load(name: &str) -> Res<Self> {
        let file = tm2_core::config_dir()
            .join("workflows")
            .join(format!("{name}.toml"));
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(toml::from_str(&text)?)
    }
}

/// A scheduled agent that reports items into a section, read from `~/.config/tm2/feeds/<name>.toml`.
#[derive(Deserialize)]
pub struct Feed {
    pub section: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    pub every_hours: u64,
    pub profile: String,
    #[serde(default)]
    pub tools: Vec<String>,
    pub prompt: String,
}

impl Feed {
    /// Every feed file that parses, with its file name without the extension.
    pub fn all() -> Vec<(String, Feed)> {
        let Ok(files) = std::fs::read_dir(tm2_core::config_dir().join("feeds")) else {
            return Vec::new();
        };
        let parse = |file: std::fs::DirEntry| {
            let path = file.path();
            let feed = toml::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            Some((path.file_stem()?.to_str()?.to_owned(), feed))
        };
        files.flatten().filter_map(parse).collect()
    }
}

pub use api::secret;

/// Whether a settings text reads as a `Config`, `Feed` or `Workflow`, so nothing the daemon cannot read is ever saved.
pub fn check<T: serde::de::DeserializeOwned>(text: &str) -> Result<(), String> {
    toml::from_str::<T>(text)
        .map(drop)
        .map_err(|e| e.message().to_owned())
}

/// What a run produced.
pub struct Output {
    pub text: String,
    /// The agent's own session id, for continuing the conversation. Claude and Codex give one.
    pub session: Option<String>,
}

/// What a runner hands back before it is turned into a recorded run.
#[derive(Default)]
struct Raw {
    text: String,
    model: Option<String>,
    input: u64,
    cached: u64,
    output: u64,
    cost: Option<f64>,
    session: Option<String>,
}

/// Runs the request and records it. The run is recorded even when it fails.
pub fn run(store: &Store, config: &Config, request: &Request) -> Res<Output> {
    let profile = config.profile(request.profile);
    // shortcut: sums every stored run; index runs by day once there are many thousands.
    let today = now() - now() % 86400;
    let feature = request
        .tags
        .iter()
        .find(|(k, _)| *k == "feature")
        .map_or("", |(_, v)| *v);
    let caps = [
        ("all", config.budget.daily),
        (feature, config.budget.features.get(feature).copied()),
    ];
    for (scope, limit) in caps {
        let Some(limit) = limit else {
            continue;
        };
        let runs = store.load::<Run>("run")?;
        let counts = |r: &&Run| {
            r.started >= today && (scope == "all" || tm2_core::tag(r, "feature") == scope)
        };
        let spent: f64 = runs.iter().filter(counts).filter_map(|r| r.cost).sum();
        if spent >= limit {
            let what = if scope == "all" {
                "The daily budget".to_owned()
            } else {
                format!("The daily budget for {scope}")
            };
            let reason = format!("{what} of ${limit:.2} is spent (${spent:.2} today).");
            // Logged once per day and scope, however often callers retry.
            let mark = format!("{today}:{scope}");
            if store.get("budget_hit", &mark)?.is_none() {
                store.put("budget_hit", &mark, "")?;
                tm2_core::audit(store, "tm2", "Paused runs: budget spent", scope, &reason);
            }
            return Err(reason.into());
        }
    }
    let (started, clock) = (now(), Instant::now());
    let result = match profile.runner.as_str() {
        "api" => api::run(config.api.as_ref(), &profile, request),
        "jev" => api::jev(&profile, request),
        agent => agents::run(agent, &profile, request),
    };
    let (raw, error) = match result {
        Ok(raw) => (raw, None),
        Err(error) => (Raw::default(), Some(error.to_string())),
    };
    let record = Run {
        profile: request.profile.into(),
        runner: profile.runner,
        cost: raw.cost.or_else(|| config.cost(&raw)),
        model: raw.model.or(profile.model).unwrap_or_default(),
        tags: request
            .tags
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        input: raw.input,
        cached: raw.cached,
        output: raw.output,
        started,
        ms: clock.elapsed().as_millis() as u64,
        error: error.clone(),
    };
    let id = format!(
        "{started:x}-{:x}-{:x}",
        std::process::id(),
        clock.elapsed().as_nanos()
    );
    store.save("run", &id, &record)?;
    match error {
        Some(error) => Err(error.into()),
        None => Ok(Output {
            text: raw.text,
            session: raw.session,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_resolves_profiles_and_prices() {
        let config: Config = toml::from_str(
            "[profiles.brief]\nrunner = \"claude\"\nmodel = \"haiku\"\n\
             [prices.\"gpt-x\"]\ninput = 2.0\noutput = 10.0\ncached = 0.5\n",
        )
        .unwrap();
        let brief = config.profile("brief");
        assert_eq!(
            (brief.runner.as_str(), brief.model.as_deref()),
            ("claude", Some("haiku"))
        );
        assert_eq!(config.profile("codex").runner, "codex");
        let raw = |model: &str| Raw {
            model: Some(model.into()),
            input: 1_000_000,
            cached: 2_000_000,
            output: 100_000,
            ..Raw::default()
        };
        assert_eq!(config.cost(&raw("gpt-x")), Some(4.0));
        assert_eq!(config.cost(&raw("unpriced")), None);
    }
}
