//! Settings: a window of its own holding everything that can be configured.
//! The values are kept in files under the config folder, which nobody needs to open:
//! this window is the way to change them. Each write is checked against what the daemon can read.

use crate::data::Ask;
use crate::style::*;
use eframe::egui::*;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use toml_edit::{DocumentMut, Item, value};

const FEATURES: [&str; 5] = ["reviews", "agents", "jobs", "feeds", "cli"];
const RUNNERS: [&str; 6] = ["claude", "codex", "pi", "opencode", "api", "jev"];
/// The sections a feed can report into.
const FED: [&str; 4] = ["Signals", "Ideas", "Security", "Support"];
/// The secret store accounts tm2 reads, and what each is for.
const KEYS: [(&str, &str); 2] = [
    (
        "slack",
        "Slack bot token, for sending notifications as direct messages",
    ),
    (
        "typesafe",
        "TypeSafe key, for profiles that use the jev runner",
    ),
];
/// Prompt texts kept as files: (file, tab it shows on, title, what it is for).
const TEXTS: [(&str, Tab, &str, &str); 4] = [
    (
        "review/principles.md",
        Tab::Reviews,
        "What needs you, and what can be stamped",
        "The review agent decides between \"needs you\" and \"safe to stamp\" from this.",
    ),
    (
        "review/prompt.md",
        Tab::Reviews,
        "Instructions for the review agent",
        "Replaces the built-in instructions when not empty.",
    ),
    (
        "principles.md",
        Tab::Reviews,
        "Your long-term goals",
        "Given to the review agent to weigh direction and product fit.",
    ),
    (
        "care.md",
        Tab::Feeds,
        "What you care about",
        "Every feed uses this to choose what is worth reporting.",
    ),
];

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    General,
    Reviews,
    Agents,
    Feeds,
    Jobs,
    Keys,
}

#[derive(Clone, PartialEq, Default)]
struct Profile {
    name: String,
    runner: String,
    model: String,
}

#[derive(Clone, PartialEq, Default)]
struct Price {
    model: String,
    input: f64,
    output: f64,
    cached: f64,
}

#[derive(Clone, PartialEq, Default)]
struct Feed {
    /// The file's name without its extension. Never shown; the feed's name is.
    file: String,
    section: String,
    name: String,
    enabled: bool,
    every: i64,
    profile: String,
    /// One tool per line.
    tools: String,
    prompt: String,
}

#[derive(Clone, PartialEq, Default)]
struct Stage {
    name: String,
    profile: String,
    gate: bool,
    prompt: String,
}

/// The main settings, with the defaults the rest of tm2 assumes when a key is absent.
#[derive(Clone, PartialEq)]
struct Values {
    auto_stamp: bool,
    auto_stamp_ci: bool,
    auto_stamp_team: bool,
    agents: bool,
    per_pass: i64,
    stamp_body: String,
    notify: bool,
    slack_user: String,
    daily: f64,
    /// Daily limit per feature, in the order of `FEATURES`.
    features: [f64; 5],
    every: i64,
    checkout: String,
    api_url: String,
    api_key: String,
    profiles: Vec<Profile>,
    prices: Vec<Price>,
}

fn number(item: &Item) -> Option<f64> {
    // A whole number in the file is still a number.
    item.as_float().or(item.as_integer().map(|i| i as f64))
}

impl Values {
    fn read(doc: &DocumentMut) -> Self {
        let at = |table: &str, key: &str| doc.get(table).and_then(|t| t.get(key));
        let flag = |table, key, default| at(table, key).and_then(Item::as_bool).unwrap_or(default);
        let text = |table, key| {
            at(table, key)
                .and_then(Item::as_str)
                .unwrap_or("")
                .to_owned()
        };
        let whole =
            |table, key, default| at(table, key).and_then(Item::as_integer).unwrap_or(default);
        let word = |t: &Item, key: &str| t.get(key).and_then(Item::as_str).unwrap_or("").to_owned();
        let amount = |t: &Item, key: &str| t.get(key).and_then(number).unwrap_or(0.);
        let tables = |name: &str| {
            let table = doc.get(name).and_then(Item::as_table_like);
            table.into_iter().flat_map(|t| t.iter()).collect::<Vec<_>>()
        };
        let limits = at("budget", "features");
        Self {
            auto_stamp: flag("review", "auto_stamp", false),
            auto_stamp_ci: flag("review", "auto_stamp_ci", true),
            auto_stamp_team: flag("review", "auto_stamp_team", false),
            agents: flag("review", "agents", true),
            per_pass: whole("review", "per_pass", 2),
            stamp_body: text("review", "stamp_body"),
            notify: flag("notifications", "enabled", true),
            slack_user: text("notifications", "slack_user"),
            daily: at("budget", "daily").and_then(number).unwrap_or(0.),
            features: FEATURES
                .map(|f| limits.and_then(|l| l.get(f)).and_then(number).unwrap_or(0.)),
            every: whole("sync", "every_seconds", 60),
            checkout: text("trunk", "checkout"),
            api_url: text("api", "url"),
            api_key: text("api", "key"),
            profiles: tables("profiles")
                .into_iter()
                .map(|(name, t)| Profile {
                    name: name.to_owned(),
                    runner: word(t, "runner"),
                    model: word(t, "model"),
                })
                .collect(),
            prices: tables("prices")
                .into_iter()
                .map(|(model, t)| Price {
                    model: model.to_owned(),
                    input: amount(t, "input"),
                    output: amount(t, "output"),
                    cached: amount(t, "cached"),
                })
                .collect(),
        }
    }

    /// The single-value settings as (table, key, value). An empty text or a zero limit means the key is absent.
    fn rows(&self) -> [(&'static str, &'static str, Item); 11] {
        let text = |s: &str| match s.trim() {
            "" => Item::None,
            s => value(s),
        };
        [
            ("review", "auto_stamp", value(self.auto_stamp)),
            ("review", "auto_stamp_ci", value(self.auto_stamp_ci)),
            ("review", "auto_stamp_team", value(self.auto_stamp_team)),
            ("review", "agents", value(self.agents)),
            ("review", "per_pass", value(self.per_pass)),
            ("review", "stamp_body", text(&self.stamp_body)),
            ("notifications", "enabled", value(self.notify)),
            ("notifications", "slack_user", text(&self.slack_user)),
            ("budget", "daily", amount(self.daily)),
            ("sync", "every_seconds", value(self.every)),
            ("trunk", "checkout", text(&self.checkout)),
        ]
    }
}

fn amount(dollars: f64) -> Item {
    match dollars {
        d if d > 0. => value(d),
        _ => Item::None,
    }
}

/// Sets a key in a table of the document, or removes it when the value is absent.
fn put(doc: &mut DocumentMut, path: &[&str], key: &str, new: Item) {
    let mut at = doc.as_item_mut();
    for name in path {
        if at.get(name).is_none() {
            at[name] = toml_edit::table();
        }
        at = &mut at[name];
    }
    match new {
        Item::None => drop(at.as_table_like_mut().map(|t| t.remove(key))),
        new => at[key] = new,
    }
}

/// Puts the settings that differ into the document, leaving the rest of it alone. Returns what changed, for the log.
fn apply(doc: &mut DocumentMut, now: &Values, saved: &Values) -> Vec<String> {
    let mut changed = Vec::new();
    for ((table, key, new), (_, _, old)) in now.rows().into_iter().zip(saved.rows()) {
        if new.to_string() != old.to_string() {
            changed.push(format!("{table}.{key} = {}", new.to_string().trim()));
            put(doc, &[table], key, new);
        }
    }
    for (i, feature) in FEATURES.into_iter().enumerate() {
        if now.features[i] != saved.features[i] {
            changed.push(format!("budget.features.{feature} = {}", now.features[i]));
            put(
                doc,
                &["budget", "features"],
                feature,
                amount(now.features[i]),
            );
        }
    }
    if (&now.api_url, &now.api_key) != (&saved.api_url, &saved.api_key) {
        changed.push("api".into());
        // The endpoint is only usable with both parts, so it is written whole or not at all.
        let whole = !now.api_url.trim().is_empty() && !now.api_key.trim().is_empty();
        match whole {
            true => {
                put(doc, &["api"], "url", value(now.api_url.trim()));
                put(doc, &["api"], "key", value(now.api_key.trim()));
            }
            false => drop(doc.as_table_mut().remove("api")),
        }
    }
    if now.profiles != saved.profiles {
        changed.push("profiles".into());
        // Only the ones gone are removed; the rest are updated in place and keep their comments.
        for old in &saved.profiles {
            if !now.profiles.iter().any(|p| p.name.trim() == old.name) {
                put(doc, &["profiles"], &old.name, Item::None);
            }
        }
        // A profile without a name or a runner is still being typed, and is left out.
        let whole = |p: &&Profile| !p.name.trim().is_empty() && !p.runner.is_empty();
        for p in now.profiles.iter().filter(whole) {
            let at = ["profiles", p.name.trim()];
            put(doc, &at, "runner", value(&p.runner));
            let model = p.model.trim();
            put(
                doc,
                &at,
                "model",
                if model.is_empty() {
                    Item::None
                } else {
                    value(model)
                },
            );
        }
    }
    if now.prices != saved.prices {
        changed.push("prices".into());
        for old in &saved.prices {
            if !now.prices.iter().any(|p| p.model.trim() == old.model) {
                put(doc, &["prices"], &old.model, Item::None);
            }
        }
        for p in now.prices.iter().filter(|p| !p.model.trim().is_empty()) {
            let at = ["prices", p.model.trim()];
            put(doc, &at, "input", value(p.input));
            put(doc, &at, "output", value(p.output));
            put(doc, &at, "cached", amount(p.cached));
        }
    }
    changed
}

impl Feed {
    fn read(file: String, doc: &DocumentMut) -> Self {
        let text = |key: &str| doc.get(key).and_then(Item::as_str).unwrap_or("").to_owned();
        let tools = doc.get("tools").and_then(Item::as_array);
        let tools = tools.into_iter().flatten().filter_map(|t| t.as_str());
        Self {
            file,
            section: text("section"),
            name: text("name"),
            enabled: doc.get("enabled").and_then(Item::as_bool).unwrap_or(false),
            every: doc
                .get("every_hours")
                .and_then(Item::as_integer)
                .unwrap_or(24),
            profile: text("profile"),
            tools: tools.collect::<Vec<_>>().join("\n"),
            prompt: text("prompt").trim().to_owned(),
        }
    }

    fn write(&self) -> String {
        let mut doc = DocumentMut::new();
        doc["section"] = value(&self.section);
        doc["name"] = value(self.name.trim());
        doc["enabled"] = value(self.enabled);
        doc["every_hours"] = value(self.every);
        doc["profile"] = value(self.profile.trim());
        let tools = self.tools.lines().map(str::trim).filter(|t| !t.is_empty());
        doc["tools"] = value(tools.collect::<toml_edit::Array>());
        doc["prompt"] = value(self.prompt.trim());
        doc.to_string()
    }
}

fn read_stages(doc: &DocumentMut) -> Vec<Stage> {
    let stages = doc.get("stage").and_then(Item::as_array_of_tables);
    let text = |t: &toml_edit::Table, key: &str| {
        t.get(key)
            .and_then(Item::as_str)
            .unwrap_or("")
            .trim()
            .to_owned()
    };
    stages
        .into_iter()
        .flat_map(|s| s.iter())
        .map(|t| Stage {
            name: text(t, "name"),
            profile: text(t, "profile"),
            gate: t.get("gate").and_then(Item::as_bool).unwrap_or(false),
            prompt: text(t, "prompt"),
        })
        .collect()
}

fn write_stages(stages: &[Stage]) -> String {
    let mut list = toml_edit::ArrayOfTables::new();
    for stage in stages {
        let mut table = toml_edit::Table::new();
        table["name"] = value(stage.name.trim());
        table["profile"] = value(stage.profile.trim());
        table["gate"] = value(stage.gate);
        table["prompt"] = value(stage.prompt.trim());
        list.push(table);
    }
    let mut doc = DocumentMut::new();
    doc["stage"] = Item::ArrayOfTables(list);
    doc.to_string()
}

/// Everything the window edits, compared with what is on disk to know what to write.
#[derive(Clone, PartialEq)]
struct State {
    v: Values,
    feeds: Vec<Feed>,
    stages: Vec<Stage>,
    /// In the order of `TEXTS`.
    texts: Vec<String>,
}

pub struct Settings {
    pub open: bool,
    /// Bring the window to the front on the next frame.
    raise: bool,
    tab: Tab,
    doc: DocumentMut,
    saved: State,
    now: State,
    /// Something was edited since the last write.
    stale: bool,
    /// Why something could not be read or written.
    error: Option<String>,
    /// The feed being edited, by position.
    feed: usize,
    /// Per key: its account, whether the secret store has it (once looked up), and the value being typed.
    keys: Vec<(String, Option<bool>, String)>,
}

fn dir() -> PathBuf {
    tm2_core::config_dir()
}

/// Written beside the file and moved over it, so a crash never leaves half a file.
fn write(file: &str, text: &str) -> Result<(), String> {
    let path = dir().join(file);
    let draft = path.with_extension("new");
    let done = std::fs::create_dir_all(path.parent().unwrap_or(&path))
        .and_then(|()| std::fs::write(&draft, text))
        .and_then(|()| std::fs::rename(&draft, &path));
    done.map_err(|e| format!("Could not save: {e}"))
}

fn load() -> (DocumentMut, State, Option<String>) {
    let read = |file: &str| std::fs::read_to_string(dir().join(file)).unwrap_or_default();
    let mut error = None;
    let mut parse = |text: String| {
        text.parse::<DocumentMut>().unwrap_or_else(|e| {
            error = Some(format!("A settings file could not be read: {e}"));
            DocumentMut::new()
        })
    };
    let doc = parse(read("config.toml"));
    let mut feeds = Vec::new();
    for file in std::fs::read_dir(dir().join("feeds"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = file.path();
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if path.extension().is_some_and(|e| e == "toml") {
            let doc = parse(std::fs::read_to_string(&path).unwrap_or_default());
            feeds.push(Feed::read(stem.to_owned(), &doc));
        }
    }
    feeds.sort_by(|a, b| (&a.section, &a.name).cmp(&(&b.section, &b.name)));
    let state = State {
        v: Values::read(&doc),
        feeds,
        stages: read_stages(&parse(read("workflows/job.toml"))),
        texts: TEXTS.iter().map(|t| read(t.0).trim().to_owned()).collect(),
    };
    (doc, state, error)
}

impl Default for Settings {
    fn default() -> Self {
        let (doc, state, error) = load();
        Self {
            open: false,
            raise: false,
            tab: Tab::General,
            doc,
            now: state.clone(),
            saved: state,
            stale: false,
            error,
            feed: 0,
            keys: Vec::new(),
        }
    }
}

impl Settings {
    /// Reads everything again, so a change made elsewhere is never overwritten by an old copy.
    fn reload(&mut self) {
        let (doc, state, error) = load();
        (self.doc, self.now, self.saved, self.error) = (doc, state.clone(), state, error);
        self.stale = false;
        self.keys.clear();
    }

    /// Opens the window on a named tab; used for screenshots.
    pub fn show_tab(&mut self, name: &str) {
        self.tab = match name {
            "reviews" => Tab::Reviews,
            "agents" => Tab::Agents,
            "feeds" => Tab::Feeds,
            "jobs" => Tab::Jobs,
            "keys" => Tab::Keys,
            _ => Tab::General,
        };
        self.show_window();
    }

    pub fn show_window(&mut self) {
        if !self.open {
            self.reload();
        }
        self.open = true;
        self.raise = true;
    }

    /// Writes what changed, after checking the daemon can read it, and logs which parts.
    fn save(&mut self, asks: &Sender<Ask>) {
        self.stale = false;
        self.error = None;
        let mut changed = Vec::new();
        let mut failed = None;
        if self.now.v != self.saved.v {
            let mut doc = self.doc.clone();
            let keys = apply(&mut doc, &self.now.v, &self.saved.v);
            let text = doc.to_string();
            let checked = tm2_runners::check::<tm2_runners::Config>(&text);
            match checked.and_then(|()| write("config.toml", &text)) {
                Ok(()) => {
                    self.doc = doc;
                    self.saved.v = self.now.v.clone();
                    changed.extend(keys);
                }
                Err(e) => failed = Some(e),
            }
        }
        if self.now.feeds != self.saved.feeds {
            for gone in &self.saved.feeds {
                if !self.now.feeds.iter().any(|f| f.file == gone.file) {
                    std::fs::remove_file(dir().join(format!("feeds/{}.toml", gone.file))).ok();
                    changed.push(format!("removed feed {}", gone.name));
                }
            }
            let mut kept = Vec::new();
            for feed in &self.now.feeds {
                if self.saved.feeds.contains(feed) {
                    kept.push(feed.clone());
                    continue;
                }
                let text = feed.write();
                let checked = tm2_runners::check::<tm2_runners::Feed>(&text);
                match checked.and_then(|()| write(&format!("feeds/{}.toml", feed.file), &text)) {
                    Ok(()) => {
                        let state = if feed.enabled { "on" } else { "off" };
                        changed.push(format!("feed {} ({state})", feed.name));
                        kept.push(feed.clone());
                    }
                    Err(e) => failed = Some(format!("Feed {}: {e}", feed.name)),
                }
            }
            self.saved.feeds = kept;
        }
        if self.now.stages != self.saved.stages {
            let text = write_stages(&self.now.stages);
            let checked = tm2_runners::check::<tm2_runners::Workflow>(&text);
            match checked.and_then(|()| write("workflows/job.toml", &text)) {
                Ok(()) => {
                    self.saved.stages = self.now.stages.clone();
                    changed.push("job stages".into());
                }
                Err(e) => failed = Some(format!("Job stages: {e}")),
            }
        }
        for (i, (file, _, title, _)) in TEXTS.iter().enumerate() {
            if self.now.texts[i] != self.saved.texts[i] {
                match write(file, &format!("{}\n", self.now.texts[i].trim())) {
                    Ok(()) => {
                        self.saved.texts[i] = self.now.texts[i].clone();
                        changed.push((*title).to_owned());
                    }
                    Err(e) => failed = Some(e),
                }
            }
        }
        self.error = failed;
        if !changed.is_empty() {
            asks.send(Ask::Note("Changed settings".into(), changed.join(", ")))
                .ok();
        }
    }

    /// The Reviews toolbar's switch for automatic approval, with a way into its settings.
    pub fn auto_approve(&mut self, ui: &mut Ui, asks: &Sender<Ask>) {
        let mut on = self.now.v.auto_stamp;
        let hint = "Approve on your behalf when the review agent marks a pull request safe to stamp. Each one is logged and announced.";
        if toggle(ui, &mut on, "Auto-approve")
            .on_hover_text(hint)
            .changed()
        {
            if !self.open {
                self.reload();
            }
            self.now.v.auto_stamp = on;
            self.save(asks);
        }
        if ui
            .button("⚙")
            .on_hover_text("Choose which pull requests may be approved automatically")
            .clicked()
        {
            self.tab = Tab::Reviews;
            self.show_window();
        }
    }

    /// Draws the window while it is open. It is a window of its own, not a dialog over the main one.
    /// `repos` and `models` are what this machine and past runs offer as choices.
    pub fn window(
        &mut self,
        ctx: &Context,
        repos: &[String],
        models: &[String],
        asks: &Sender<Ask>,
    ) {
        if !self.open {
            return;
        }
        let id = ViewportId::from_hash_of("settings");
        let builder = ViewportBuilder::default()
            .with_title("Settings")
            .with_inner_size([700., 720.])
            .with_min_inner_size([620., 420.]);
        let (mut close, mut idle) = (false, false);
        let before = self.now.clone();
        ctx.show_viewport_immediate(id, builder, |ctx, _| {
            TopBottomPanel::top("settings tabs")
                .frame(Frame::NONE)
                .show(ctx, |ui| {
                    bar(ui, 38., |ui| {
                        ui.add_space(4.);
                        for (tab, name) in [
                            (Tab::General, "General"),
                            (Tab::Reviews, "Reviews"),
                            (Tab::Agents, "Agents"),
                            (Tab::Feeds, "Feeds"),
                            (Tab::Jobs, "Jobs"),
                            (Tab::Keys, "Keys"),
                        ] {
                            ui.selectable_value(&mut self.tab, tab, name);
                        }
                    });
                });
            CentralPanel::default()
                .frame(Frame::NONE.fill(Color32::from_gray(236)))
                .show(ctx, |ui| {
                    ScrollArea::vertical()
                        .id_salt(self.tab as u8)
                        .auto_shrink(false)
                        .show(ui, |ui| {
                            Frame::NONE.inner_margin(18).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 7.;
                                if let Some(error) = &self.error {
                                    ui.label(RichText::new(error).color(AMBER));
                                    ui.add_space(6.);
                                }
                                match self.tab {
                                    Tab::General => self.general(ui, repos),
                                    Tab::Reviews => self.reviews(ui),
                                    Tab::Agents => self.agents(ui, models),
                                    Tab::Feeds => self.feeds(ui),
                                    Tab::Jobs => self.jobs(ui),
                                    Tab::Keys => self.keys(ui, asks),
                                }
                                self.texts(ui);
                            });
                        });
                });
            close = ctx.input(|i| i.viewport().close_requested())
                || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::W));
            // A value is written once it is no longer being typed or dragged.
            idle = !ctx.is_using_pointer() && ctx.memory(|m| m.focused().is_none());
        });
        if std::mem::take(&mut self.raise) {
            ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
        }
        self.stale |= self.now != before;
        if self.stale && (idle || close) {
            self.save(asks);
        }
        if close {
            self.open = false;
        }
    }

    /// The prompt texts that belong to the open tab.
    fn texts(&mut self, ui: &mut Ui) {
        for (i, (_, tab, title, purpose)) in TEXTS.iter().enumerate() {
            if *tab == self.tab {
                head(ui, title);
                note(ui, purpose);
                ui.add(
                    TextEdit::multiline(&mut self.now.texts[i])
                        .desired_rows(6)
                        .desired_width(f32::INFINITY),
                );
            }
        }
    }

    fn general(&mut self, ui: &mut Ui, repos: &[String]) {
        let v = &mut self.now.v;
        ui.label(bold("Notifications", 13.));
        ui.checkbox(&mut v.notify, "Show system notifications");
        ui.horizontal(|ui| {
            ui.label("Also send to Slack user");
            ui.add(
                TextEdit::singleline(&mut v.slack_user)
                    .desired_width(160.)
                    .hint_text("U01234567"),
            );
        });
        note(ui, "Slack also needs its bot token, on the Keys tab.");

        head(ui, "Budget");
        note(
            ui,
            "Dollars per day. Agent runs are refused once a limit is spent. $0 means no limit.",
        );
        Grid::new("budgets")
            .num_columns(2)
            .spacing([12., 7.])
            .show(ui, |ui| {
                fn dollars(v: &mut f64) -> DragValue<'_> {
                    DragValue::new(v).range(0.0..=1000.0).speed(0.5).prefix("$")
                }
                ui.label("All agents together");
                ui.add(dollars(&mut v.daily));
                ui.end_row();
                for (i, name) in ["Reviews", "Agent sessions", "Jobs", "Feeds", "Command line"]
                    .into_iter()
                    .enumerate()
                {
                    ui.label(name);
                    ui.add(dollars(&mut v.features[i]));
                    ui.end_row();
                }
            });

        head(ui, "GitHub");
        ui.horizontal(|ui| {
            ui.label("Sync every");
            ui.add(DragValue::new(&mut v.every).range(10..=3600).suffix(" s"));
        });

        head(ui, "Merge queue");
        ui.label("Checkout whose Trunk merge queue the Inbox shows");
        folder_picker(ui, "trunk checkout", &mut v.checkout, repos);
    }

    fn reviews(&mut self, ui: &mut Ui) {
        let v = &mut self.now.v;
        ui.label(bold("Automatic approval", 13.));
        toggle(
            ui,
            &mut v.auto_stamp,
            "Approve pull requests the review agent marks safe to stamp",
        );
        note(
            ui,
            "Every automatic approval is logged and raises a notification.",
        );
        ui.add_enabled_ui(v.auto_stamp, |ui| {
            ui.checkbox(&mut v.auto_stamp_ci, "Only when CI has passed");
            ui.checkbox(&mut v.auto_stamp_team, "Only pull requests from my team");
        });

        head(ui, "Review agent");
        ui.checkbox(
            &mut v.agents,
            "Have agents review and brief each pull request",
        );
        ui.horizontal(|ui| {
            ui.label("Pull requests reviewed per pass");
            ui.add(DragValue::new(&mut v.per_pass).range(1..=10));
        });
        ui.label("Text posted with an approval that has no note");
        ui.add(
            TextEdit::singleline(&mut v.stamp_body)
                .desired_width(f32::INFINITY)
                .hint_text("Nothing. Markdown works, such as ![stamp](https://…)"),
        );
    }

    fn agents(&mut self, ui: &mut Ui, models: &[String]) {
        let v = &mut self.now.v;
        ui.label(bold("Profiles", 13.));
        note(
            ui,
            "A profile names the agent and model for one kind of work: review and brief for pull requests, feed for feeds, and any name a job stage uses. A name without a profile is used as an agent with its own default model.",
        );
        let mut gone = None;
        Grid::new("profiles")
            .num_columns(4)
            .spacing([8., 6.])
            .show(ui, |ui| {
                for name in ["Profile", "Agent", "Model", ""] {
                    ui.label(small(name));
                }
                ui.end_row();
                for (i, p) in v.profiles.iter_mut().enumerate() {
                    ui.add(
                        TextEdit::singleline(&mut p.name)
                            .min_size(vec2(120., 0.))
                            .desired_width(120.),
                    );
                    ComboBox::from_id_salt(("runner", i))
                        .selected_text(&p.runner)
                        .width(100.)
                        .show_ui(ui, |ui| {
                            for runner in RUNNERS {
                                ui.selectable_value(&mut p.runner, runner.into(), runner);
                            }
                        });
                    choice(
                        ui,
                        ("model", i),
                        &mut p.model,
                        models,
                        230.,
                        "The agent's default",
                    );
                    if ui.button("Remove").clicked() {
                        gone = Some(i);
                    }
                    ui.end_row();
                }
            });
        if let Some(i) = gone {
            v.profiles.remove(i);
        }
        if ui.button("Add Profile").clicked() {
            v.profiles.push(Profile {
                runner: "claude".into(),
                ..Profile::default()
            });
        }

        head(ui, "Prices");
        note(
            ui,
            "Dollars per million tokens, for agents that report tokens but no cost. Without a price, a run counts as $0 against the budget.",
        );
        let mut gone = None;
        Grid::new("prices")
            .num_columns(5)
            .spacing([8., 6.])
            .show(ui, |ui| {
                for name in ["Model", "Input", "Output", "Cached input", ""] {
                    ui.label(small(name));
                }
                ui.end_row();
                for (i, p) in v.prices.iter_mut().enumerate() {
                    choice(ui, ("priced", i), &mut p.model, models, 230., "Model name");
                    for amount in [&mut p.input, &mut p.output, &mut p.cached] {
                        ui.add(
                            DragValue::new(amount)
                                .range(0.0..=1000.0)
                                .speed(0.05)
                                .prefix("$"),
                        );
                    }
                    if ui.button("Remove").clicked() {
                        gone = Some(i);
                    }
                    ui.end_row();
                }
            });
        if let Some(i) = gone {
            v.prices.remove(i);
        }
        if ui.button("Add Price").clicked() {
            v.prices.push(Price::default());
        }

        head(ui, "Model API");
        note(
            ui,
            "For profiles whose agent is \"api\": a chat completions address in the OpenAI format, and the name of its key on the Keys tab.",
        );
        Grid::new("api")
            .num_columns(2)
            .spacing([12., 7.])
            .show(ui, |ui| {
                ui.label("Address");
                ui.add(
                    TextEdit::singleline(&mut v.api_url)
                        .desired_width(420.)
                        .hint_text("https://openrouter.ai/api/v1/chat/completions"),
                );
                ui.end_row();
                ui.label("Key name");
                ui.add(
                    TextEdit::singleline(&mut v.api_key)
                        .desired_width(160.)
                        .hint_text("openrouter"),
                );
                ui.end_row();
            });
    }

    /// Profile names a feed or a job stage can choose from: the profiles, then the agents themselves.
    fn profile_names(&self) -> Vec<String> {
        let named = self.now.v.profiles.iter().map(|p| p.name.clone());
        let bare = RUNNERS[..4].iter().map(|r| (*r).to_owned());
        named.chain(bare).filter(|n| !n.is_empty()).collect()
    }

    fn feeds(&mut self, ui: &mut Ui) {
        let profiles = self.profile_names();
        ui.label(bold("Feeds", 13.));
        note(
            ui,
            "A feed is an agent that runs on a schedule and reports into a section. It reads text written by other people and may use its listed tools without asking, so turn on only feeds whose tools you accept it using on its own.",
        );
        ui.horizontal(|ui| {
            let shown = self
                .now
                .feeds
                .get(self.feed)
                .map_or("No feeds", |f| f.name.as_str());
            ComboBox::from_id_salt("feed")
                .selected_text(shown)
                .width(260.)
                .show_ui(ui, |ui| {
                    for (i, feed) in self.now.feeds.iter().enumerate() {
                        let state = if feed.enabled { "on" } else { "off" };
                        let name = format!("{}  ·  {}  ·  {state}", feed.name, feed.section);
                        ui.selectable_value(&mut self.feed, i, name);
                    }
                });
            if ui.button("New Feed").clicked() {
                // The file's name only has to be free; the feed is known by the name typed below.
                let taken = |n: &String| self.now.feeds.iter().any(|f| &f.file == n);
                let file = (1..).map(|n| format!("feed-{n}")).find(|n| !taken(n));
                self.now.feeds.push(Feed {
                    file: file.unwrap_or_default(),
                    section: FED[0].into(),
                    name: "New feed".into(),
                    every: 24,
                    profile: "feed".into(),
                    ..Feed::default()
                });
                self.feed = self.now.feeds.len() - 1;
            }
        });
        let mut remove = false;
        if let Some(feed) = self.now.feeds.get_mut(self.feed) {
            ui.add_space(4.);
            toggle(ui, &mut feed.enabled, "Run this feed");
            Grid::new("feed")
                .num_columns(2)
                .spacing([12., 7.])
                .show(ui, |ui| {
                    ui.label("Name");
                    ui.add(TextEdit::singleline(&mut feed.name).desired_width(260.));
                    ui.end_row();
                    ui.label("Reports into");
                    ComboBox::from_id_salt("feed section")
                        .selected_text(&feed.section)
                        .show_ui(ui, |ui| {
                            for section in FED {
                                ui.selectable_value(&mut feed.section, section.into(), section);
                            }
                        });
                    ui.end_row();
                    ui.label("Runs every");
                    ui.add(DragValue::new(&mut feed.every).range(1..=168).suffix(" h"));
                    ui.end_row();
                    ui.label("Profile");
                    choice(
                        ui,
                        "feed profile",
                        &mut feed.profile,
                        &profiles,
                        200.,
                        "Profile or agent",
                    );
                    ui.end_row();
                });
            ui.label("What to look for");
            ui.add(
                TextEdit::multiline(&mut feed.prompt)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            ui.label("Tools it may use without asking, one per line");
            ui.add(
                TextEdit::multiline(&mut feed.tools)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY)
                    .font(TextStyle::Monospace),
            );
            remove = ui
                .button("Delete This Feed")
                .on_hover_text("Removes the feed. Items it already reported stay.")
                .clicked();
        }
        if remove {
            self.now.feeds.remove(self.feed);
            self.feed = self.feed.saturating_sub(1);
        }
    }

    fn jobs(&mut self, ui: &mut Ui) {
        let profiles = self.profile_names();
        ui.label(bold("Job stages", 13.));
        note(
            ui,
            "A job runs these stages in order, each as one agent run in the job's own worktree. The request is in .tm2/request.md there, and stages hand work to each other through files in .tm2/.",
        );
        let mut gone = None;
        for (i, stage) in self.now.stages.iter_mut().enumerate() {
            ui.add_space(6.);
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(bold(format!("{}.", i + 1), 13.));
                ui.add(
                    TextEdit::singleline(&mut stage.name)
                        .desired_width(120.)
                        .hint_text("Stage name"),
                );
                choice(
                    ui,
                    ("stage profile", i),
                    &mut stage.profile,
                    &profiles,
                    160.,
                    "Profile or agent",
                );
                ui.checkbox(&mut stage.gate, "Pause for me after it");
                end(ui, |ui| {
                    if ui.button("Remove").clicked() {
                        gone = Some(i);
                    }
                });
            });
            ui.add(
                TextEdit::multiline(&mut stage.prompt)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
        }
        if let Some(i) = gone {
            self.now.stages.remove(i);
        }
        ui.add_space(6.);
        if ui.button("Add Stage").clicked() {
            self.now.stages.push(Stage {
                profile: "codex".into(),
                ..Stage::default()
            });
        }
    }

    fn keys(&mut self, ui: &mut Ui, asks: &Sender<Ask>) {
        if self.keys.is_empty() {
            // shortcut: asks the secret store in a frame, once per opening of the window; move off the frame if it is ever slow.
            let api = self.saved.v.api_key.trim().to_owned();
            let named = KEYS
                .iter()
                .map(|k| k.0.to_owned())
                .chain((!api.is_empty()).then_some(api));
            self.keys = named
                .map(|a| (a.clone(), has_secret(&a), String::new()))
                .collect();
        }
        ui.label(bold("Keys", 13.));
        note(
            ui,
            "Keys are kept in the system's secret store, never in tm2's own files, and are never shown again after saving. GitHub and each agent use their own sign-in and need no key here.",
        );
        let mut error = None;
        for (account, has, draft) in &mut self.keys {
            let purpose = KEYS
                .iter()
                .find(|k| k.0 == account)
                .map_or("Key for the model API on the Agents tab", |k| k.1);
            head(ui, account);
            note(ui, purpose);
            ui.horizontal(|ui| {
                let state = match has {
                    Some(true) => small("Saved").color(Color32::from_rgb(28, 128, 64)),
                    Some(false) => small("Not set"),
                    None => small("Unknown"),
                };
                ui.add(
                    TextEdit::singleline(draft)
                        .password(true)
                        .desired_width(300.)
                        .hint_text(if *has == Some(true) {
                            "Replace the saved key"
                        } else {
                            "Paste the key"
                        }),
                );
                if ui
                    .add_enabled(!draft.trim().is_empty(), Button::new("Save"))
                    .clicked()
                {
                    match set_secret(account, draft.trim()) {
                        Ok(()) => {
                            *has = Some(true);
                            draft.clear();
                            asks.send(Ask::Note("Saved a key".into(), account.clone()))
                                .ok();
                        }
                        Err(e) => error = Some(e),
                    }
                }
                ui.label(state);
            });
        }
        if error.is_some() {
            self.error = error;
        }
    }
}

fn head(ui: &mut Ui, name: &str) {
    ui.add_space(10.);
    ui.label(bold(name, 13.));
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(Label::new(small(text)).wrap());
}

/// A text field with a menu of known values beside it: pick one, or type any other.
fn choice(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    text: &mut String,
    options: &[String],
    width: f32,
    hint: &str,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        ui.add(
            TextEdit::singleline(text)
                .id_salt(id)
                .desired_width(width - 28.)
                .hint_text(hint),
        );
        ui.add_enabled_ui(!options.is_empty(), |ui| {
            ui.menu_button("▾", |ui| {
                for option in options {
                    if ui.selectable_label(text == option, option).clicked() {
                        *text = option.clone();
                        ui.close();
                    }
                }
            });
        });
    });
}

/// Whether the system secret store holds a key for tm2 under this account. None when it cannot be asked.
fn has_secret(account: &str) -> Option<bool> {
    use std::process::{Command, Stdio};
    let mut ask = if cfg!(target_os = "macos") {
        let mut c = Command::new("security");
        // Without -w this reads the entry's description only, never the key itself.
        c.args(["find-generic-password", "-s", "tm2", "-a", account]);
        c
    } else {
        let mut c = Command::new("secret-tool");
        c.args(["lookup", "service", "tm2", "account", account]);
        c
    };
    let status = ask.stdout(Stdio::null()).stderr(Stdio::null()).status();
    status.ok().map(|s| s.success())
}

/// Saves a key in the system secret store. The key goes in through the tool's input, never on a
/// command line, where other programs on the machine could read it.
fn set_secret(account: &str, key: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let plain = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_graphic() && !"\"'\\".contains(c))
    };
    if !plain(account) || !plain(key) {
        return Err("A key cannot contain spaces, quotes or backslashes.".into());
    }
    let (mut tool, input) = if cfg!(target_os = "macos") {
        let mut c = Command::new("security");
        c.arg("-i");
        let line = format!("add-generic-password -U -s tm2 -a {account} -w {key}\n");
        (c, line)
    } else {
        let mut c = Command::new("secret-tool");
        c.args(["store", "--label=tm2", "service", "tm2", "account", account]);
        (c, key.to_owned())
    };
    let mut child = tool
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("The secret store could not be reached: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let done = child.wait().map_err(|e| e.to_string())?;
    // The macOS tool reports success for its session even when the command in it failed, so look.
    match done.success() && has_secret(account) != Some(false) {
        true => Ok(()),
        false => Err("The secret store did not accept the key.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_only_what_changed_and_keeps_comments() {
        let file = "# top\n[profiles.review]\nrunner = \"codex\"\n\n[review]\n# why\nauto_stamp = false\nper_pass = 2\n\n[budget]\ndaily = 10.0\n";
        let mut doc: DocumentMut = file.parse().unwrap();
        let saved = Values::read(&doc);
        assert!(!saved.auto_stamp && saved.auto_stamp_ci && saved.daily == 10.);
        assert_eq!(saved.profiles.len(), 1);
        let mut now = saved.clone();
        now.auto_stamp = true;
        now.daily = 0.;
        now.slack_user = "U1".into();
        now.features[2] = 20.;
        now.profiles[0].model = "m".into();
        now.profiles.push(Profile {
            name: "feed".into(),
            runner: "claude".into(),
            model: String::new(),
        });
        now.prices.push(Price {
            model: "m".into(),
            input: 1.5,
            output: 10.,
            cached: 0.,
        });
        now.api_url = "https://example.test/v1".into(); // no key name yet, so not written
        let changed = apply(&mut doc, &now, &saved);
        assert_eq!(changed.len(), 7);
        let out = doc.to_string();
        assert!(out.contains("# top") && out.contains("# why"));
        assert!(out.contains("auto_stamp = true") && out.contains("per_pass = 2"));
        assert!(!out.contains("daily") && !out.contains("auto_stamp_ci") && !out.contains("[api]"));
        tm2_runners::check::<tm2_runners::Config>(&out).unwrap();
        now.api_url.clear();
        assert!(Values::read(&doc) == now);
    }

    #[test]
    fn feeds_and_stages_survive_a_round_trip() {
        let feed = Feed {
            file: "f".into(),
            section: "Security".into(),
            name: "N".into(),
            enabled: true,
            every: 4,
            profile: "feed".into(),
            tools: "a\nb".into(),
            prompt: "Line one.\nLine \"two\".".into(),
        };
        let text = feed.write();
        tm2_runners::check::<tm2_runners::Feed>(&text).unwrap();
        assert!(Feed::read("f".into(), &text.parse().unwrap()) == feed);
        let stages = vec![Stage {
            name: "spec".into(),
            profile: "codex".into(),
            gate: true,
            prompt: "Do it.\nWell.".into(),
        }];
        let text = write_stages(&stages);
        tm2_runners::check::<tm2_runners::Workflow>(&text).unwrap();
        assert!(read_stages(&text.parse().unwrap()) == stages);
    }
}
