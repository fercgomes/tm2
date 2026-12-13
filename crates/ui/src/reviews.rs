use crate::data::{Ask, Loader, Update};
use crate::style::*;
use eframe::egui::*;
use std::collections::HashMap;
use tm2_core::diff::{Diff, Kind};
use tm2_core::triage::{Review, Triage};
use tm2_core::{Action, Pr, Sent, Status, Verb, now};

const LIST_ROW: f32 = 70.;
const LIST_HEADER: f32 = 26.;
const AVATAR: f32 = 26.;
const DIFF_ROW: f32 = 18.;
const GUTTER: f32 = 92.;

pub struct Reviews {
    prs: Vec<Pr>,
    /// Text shown for each pull request, built once when the queue changes.
    texts: Vec<RowText>,
    /// The list top to bottom: section headers and pull requests, with each one's offset.
    items: Vec<(f32, Item)>,
    /// The agents' verdict per pull request URL.
    triage: HashMap<String, Triage>,
    /// The agents' full review of the selected pull request only.
    review: Option<Review>,
    /// Where the review's comments sit in the open diff; see `place`.
    marks: Vec<(usize, usize)>,
    /// Which of the review's comments are ticked to be posted, by position.
    picked: Vec<bool>,
    /// The detail pane is shown. Closed at launch: the list alone is enough to stamp and dismiss.
    pub open: bool,
    /// Which part of the open pull request the detail pane shows.
    tab: Tab,
    /// The open pull request's review threads on GitHub, once asked for.
    threads: Option<tm2_core::Threads>,
    /// The threads of the open pull request were asked for since it was selected.
    asked_threads: bool,
    /// Holds the detail page scrolled this far down; used for screenshots.
    scroll: Option<f32>,
    /// Usage totals for the Usage section. shortcut: lives here because this struct owns the
    /// loader; give sections a shared owner of loaded data when a third one needs it.
    pub usage: Vec<tm2_core::Usage>,
    /// The same runs totalled per feature and profile.
    pub usage_features: Vec<tm2_core::Usage>,
    /// What tmux says about each agent's terminal.
    pub panes: Vec<crate::tmux::Pane>,
    /// Git repositories on this machine, for the New Session form.
    pub repos: Vec<String>,
    /// Outside calls in progress, for the status bar. Same shortcut as `usage`.
    pub activity: Vec<String>,
    /// The audit log, for the Log section. Same shortcut as `usage`.
    pub audit: Vec<tm2_core::Event>,
    /// Agent sessions, for the Agents section. Same shortcut as `usage`.
    pub sessions: Vec<tm2_core::Session>,
    dismissed: Vec<String>,
    show_dismissed: bool,
    /// Kept up to date by `count_waiting`, so the toolbar never recounts per frame.
    waiting: usize,
    /// Author pictures for the pull requests in the queue only.
    avatars: HashMap<String, TextureHandle>,
    ctx: Context,
    /// Indexes into `prs` that pass the filter. Rebuilt only when either changes.
    visible: Vec<usize>,
    selected: Option<String>,
    /// Only the selected pull request's diff is kept in memory.
    diff: Option<Result<Diff, String>>,
    status: Status,
    /// Review actions, shown from the moment they are made.
    actions: Vec<Action>,
    /// The review being written in the dialog.
    draft: Option<(Verb, String)>,
    /// The pull request a Stamp button was pressed for, by address, until it is confirmed or cancelled.
    stamping: Option<String>,
    filter: String,
    /// Scroll the list to the selection on the next frame.
    follow: bool,
    pub loader: Loader,
    pub loaded: bool,
    /// Auto-scrolls for the frame-time benchmark.
    pub bench: bool,
}

impl Reviews {
    pub fn new(ctx: &Context, selected: Option<String>) -> Self {
        let mut this = Self {
            prs: Vec::new(),
            texts: Vec::new(),
            items: Vec::new(),
            triage: HashMap::new(),
            review: None,
            picked: Vec::new(),
            marks: Vec::new(),
            // TM2_REVIEW and TM2_TAB open the pane on a tab, for screenshots.
            open: std::env::var_os("TM2_REVIEW").is_some(),
            tab: match std::env::var("TM2_TAB").as_deref() {
                Ok("description") => Tab::Description,
                Ok("diff") => Tab::Diff,
                Ok("comments") => Tab::Comments,
                _ => Tab::Review,
            },
            threads: None,
            asked_threads: false,
            scroll: std::env::var("TM2_SCROLL")
                .ok()
                .and_then(|s| s.parse().ok()),
            usage: Vec::new(),
            usage_features: Vec::new(),
            panes: Vec::new(),
            repos: Vec::new(),
            activity: Vec::new(),
            audit: Vec::new(),
            sessions: Vec::new(),
            dismissed: Vec::new(),
            show_dismissed: false,
            waiting: 0,
            avatars: HashMap::new(),
            ctx: ctx.clone(),
            visible: Vec::new(),
            diff: None,
            status: Status::default(),
            actions: Vec::new(),
            draft: None,
            stamping: None,
            filter: String::new(),
            follow: true,
            loader: crate::data::start(ctx.clone(), selected.clone()),
            selected,
            loaded: false,
            bench: false,
        };
        if std::env::var_os("TM2_OPEN_REVIEW").is_some() {
            this.draft = Some((Verb::Approve, String::new())); // for screenshots of the dialog
        }
        let tab = this.tab;
        // The first frame must already show the stored queue, so wait for the first read.
        while !this.loaded {
            match this.loader.updates.recv() {
                Ok(update) => this.apply(update),
                Err(_) => break,
            }
        }
        this.tab = tab;
        if std::env::var_os("TM2_STAMP").is_some() {
            this.stamping = this.selected.clone(); // for screenshots of the confirmation
        }
        this
    }

    /// Pull requests still waiting on the user: not dismissed and not yet reviewed here.
    pub fn pending(&self) -> usize {
        self.waiting
    }

    pub fn selected(&self) -> Option<&String> {
        self.selected.as_ref()
    }

    pub fn fill_for_bench(&mut self) {
        self.bench = true;
        let pr = |i: u32| Pr {
            url: format!("bench/{i}"),
            repo: "acme/api".into(),
            number: i,
            title: format!("Retry failed webhook deliveries, part {i}"),
            author: "maya".into(),
            head: "feat/webhook-retries".into(),
            base: "main".into(),
            additions: 120,
            deletions: 48,
            files: 6,
            checks: Some("SUCCESS".into()),
            waiting: now() - 3600 * i as u64,
            team: i.is_multiple_of(2),
            reviews: vec![("sam".into(), "APPROVED".into())],
            requested: vec!["lee".into()],
            threads: 4,
            open: 1,
            resolved: 3,
            comments: 9,
            ..Pr::default()
        };
        self.prs = (0..1000).map(pr).collect();
        self.retext();
        self.refilter();
        self.selected = Some("bench/0".into());
        let mut text = String::new();
        for file in 0..50 {
            text +=
                &format!("diff --git a/src/file{file}.rs b/src/file{file}.rs\n@@ -1,98 +1,98 @@\n");
            for line in 0..98 {
                let sign = [" ", "-", "+"][line % 3];
                text +=
                    &format!("{sign}    let attempt_{line} = job.attempts + {line}; // retry\n");
            }
        }
        self.diff = Some(Ok(Diff::parse(text)));
    }

    /// Takes in everything the loader has ready. Called at the start of each frame.
    pub fn poll(&mut self) {
        while let Ok(update) = self.loader.updates.try_recv() {
            if !self.bench {
                self.apply(update);
            }
        }
    }

    fn apply(&mut self, update: Update) {
        match update {
            Update::Prs(prs) => {
                self.avatars
                    .retain(|login, _| prs.iter().any(|pr| &pr.author == login));
                self.prs = prs;
                self.loaded = true;
                self.retext();
                self.refilter();
            }
            Update::Status(status) => self.status = status,
            Update::Actions(actions) => {
                self.actions = actions;
                self.count_waiting();
            }
            Update::Triage(all) => {
                self.triage = all.into_iter().collect();
                self.retext();
            }
            Update::Review(url, review) => {
                if self.selected.as_ref() == Some(&url) {
                    // Ticks survive a resend of the same review; a new review starts unticked.
                    if self.review.as_ref() != Some(&review) {
                        self.picked = vec![false; review.comments.len()];
                    }
                    self.review = Some(review);
                    self.remark();
                }
            }
            Update::Usage(usage, features) => {
                self.usage = usage;
                self.usage_features = features;
            }
            Update::Repos(repos) => self.repos = repos,
            Update::Activity(activity) => self.activity = activity,
            Update::Audit(audit) => self.audit = audit,
            Update::Sessions(sessions) => self.sessions = sessions,
            Update::Panes(panes) => self.panes = panes,
            Update::Dismissed(urls) => {
                self.dismissed = urls;
                self.refilter();
            }
            Update::Avatar(login, pixels) => {
                let side = (pixels.len() as f64 / 4.).sqrt() as usize;
                if side > 0 && side * side * 4 == pixels.len() {
                    let image = ColorImage::from_rgba_unmultiplied([side, side], &pixels);
                    let texture = self.ctx.load_texture(&login, image, TextureOptions::LINEAR);
                    self.avatars.insert(login, texture);
                }
            }
            Update::Threads(url, threads) => {
                if self.selected.as_ref() == Some(&url) {
                    self.threads = Some(threads);
                }
            }
            Update::Diff(url, diff) => {
                if self.selected.as_ref() == Some(&url) {
                    self.diff = Some(diff);
                    self.remark();
                }
            }
        }
    }

    /// Rebuilds the list: your team first, then everyone else, each oldest wait first,
    /// then the dismissed ones when shown.
    fn refilter(&mut self) {
        let query = self.filter.trim().to_lowercase();
        let matches = |pr: &Pr| {
            query.is_empty()
                || format!("{} #{} {} {}", pr.repo, pr.number, pr.title, pr.author)
                    .to_lowercase()
                    .contains(&query)
        };
        let mut shown: Vec<usize> = (0..self.prs.len())
            .filter(|&i| matches(&self.prs[i]))
            .collect();
        shown.sort_by_key(|&i| self.prs[i].waiting);
        let hidden = |i: &usize| self.dismissed.contains(&self.prs[*i].url);
        let sections = [
            (
                "Your team",
                shown
                    .iter()
                    .copied()
                    .filter(|i| !hidden(i) && self.prs[*i].team)
                    .collect::<Vec<_>>(),
            ),
            (
                "Everyone else",
                shown
                    .iter()
                    .copied()
                    .filter(|i| !hidden(i) && !self.prs[*i].team)
                    .collect(),
            ),
            ("Dismissed", shown.iter().copied().filter(hidden).collect()),
        ];
        self.visible.clear();
        self.items.clear();
        let mut top = 0.;
        for (title, members) in sections {
            if members.is_empty() {
                continue;
            }
            self.items.push((top, Item::Header(title, members.len())));
            top += LIST_HEADER;
            if title == "Dismissed" && !self.show_dismissed {
                continue;
            }
            for i in members {
                self.items.push((top, Item::Pr(i)));
                self.visible.push(i);
                top += LIST_ROW;
            }
        }
        self.items.push((top, Item::End));
        self.count_waiting();
        if self.position().is_none() && !self.prs.is_empty() {
            let first = self.visible.first().map(|&i| self.prs[i].url.clone());
            self.select(first);
        }
    }

    /// Rebuilds the row texts after the queue or the agents' verdicts change.
    fn retext(&mut self) {
        let of = |pr: &Pr| RowText::of(pr, self.triage.get(&pr.url).filter(|t| t.sha == pr.sha));
        self.texts = self.prs.iter().map(of).collect();
    }

    /// The agent comments the user ticked to post with their review.
    fn ticked(&self) -> Vec<tm2_core::triage::Comment> {
        let comments = self.review.iter().flat_map(|r| &r.comments);
        comments
            .zip(&self.picked)
            .filter(|(_, on)| **on)
            .map(|(c, _)| c.clone())
            .collect()
    }

    /// Asks the agents for a fresh review of the selected pull request.
    fn rereview(&mut self) {
        if let Some(url) = self.selected.clone() {
            self.triage.remove(&url);
            self.review = None;
            self.marks.clear();
            self.picked.clear();
            self.retext();
            self.loader.asks.send(Ask::Rereview(url)).ok();
        }
    }

    /// Finds where the agents' comments go in the diff, once both have arrived.
    fn remark(&mut self) {
        self.marks = match (&self.diff, &self.review) {
            (Some(Ok(diff)), Some(review)) => place(diff, &review.comments),
            _ => Vec::new(),
        };
    }

    fn count_waiting(&mut self) {
        let waiting =
            |pr: &&Pr| !self.dismissed.contains(&pr.url) && latest(pr, &self.actions).is_none();
        self.waiting = self.prs.iter().filter(waiting).count();
    }

    /// Hides the selected pull request from the queue, or brings a dismissed one back.
    fn toggle_dismissed(&mut self) {
        if let Some(url) = self.current().map(|pr| pr.url.clone()) {
            self.dismiss(url);
        }
    }

    /// Hides a pull request from the queue, or brings a dismissed one back.
    fn dismiss(&mut self, url: String) {
        let hide = !self.dismissed.contains(&url);
        self.dismissed.retain(|u| u != &url);
        if hide {
            if self.selected.as_ref() == Some(&url) {
                self.step(1); // move on before it leaves the list
            }
            self.dismissed.push(url.clone());
        }
        self.loader.asks.send(Ask::Dismiss(url, hide)).ok();
        self.refilter();
    }

    fn position(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.visible
            .iter()
            .position(|&i| &self.prs[i].url == selected)
    }

    fn select(&mut self, url: Option<String>) {
        if self.selected != url {
            self.selected = url.clone();
            self.diff = None;
            self.review = None;
            self.threads = None;
            self.asked_threads = false;
            self.tab = Tab::Review;
            self.marks.clear();
            self.picked.clear();
            self.follow = true;
            self.loader.asks.send(Ask::Diff(url)).ok();
        }
    }

    fn step(&mut self, by: isize) {
        if let Some(last) = self.visible.len().checked_sub(1) {
            let at = self
                .position()
                .unwrap_or(0)
                .saturating_add_signed(by)
                .min(last);
            self.select(Some(self.prs[self.visible[at]].url.clone()));
        }
    }

    fn current(&self) -> Option<&Pr> {
        self.position().map(|at| &self.prs[self.visible[at]])
    }

    fn start_review(&mut self) {
        if self.current().is_some() {
            self.draft = Some((Verb::Approve, String::new()));
        }
    }

    /// Shows the review at once and hands it to the loader to be stored and sent.
    fn act(&mut self, verb: Verb, body: String) {
        if let Some(url) = self.current().map(|pr| pr.url.clone()) {
            self.act_on(&url, verb, body);
        }
    }

    /// Reviews any pull request in the list. Ticked agent comments belong to the open one, so only it sends them.
    fn act_on(&mut self, url: &str, verb: Verb, body: String) {
        let Some(pr) = self.prs.iter().find(|pr| pr.url == url) else {
            return;
        };
        let open = self.selected.as_deref() == Some(url);
        let comments = if open { self.ticked() } else { Vec::new() };
        let action = Action {
            verb,
            url: pr.url.clone(),
            repo: pr.repo.clone(),
            number: pr.number,
            sha: pr.sha.clone(),
            body,
            comments,
            state: Sent::Pending,
            at: now(),
        };
        self.actions.retain(|a| a.key() != action.key());
        self.actions.push(action.clone());
        if open {
            self.picked.fill(false);
        }
        self.count_waiting();
        self.loader.asks.send(Ask::Act(action)).ok();
    }

    fn sync(&mut self) {
        self.loader.asks.send(Ask::Sync).ok();
    }

    pub fn keys(&mut self, ctx: &Context) {
        if self.draft.is_some() || self.stamping.is_some() {
            return; // the dialog owns the keyboard
        }
        let filter = Id::new("filter");
        let typing = ctx.memory(|m| m.focused() == Some(filter));
        let pressed = |mods, key| ctx.input_mut(|i| i.consume_key(mods, key));
        if pressed(Modifiers::COMMAND, Key::F) {
            ctx.memory_mut(|m| m.request_focus(filter));
        }
        if pressed(Modifiers::COMMAND, Key::R) {
            self.sync();
        }
        if pressed(Modifiers::COMMAND, Key::Enter) {
            self.start_review();
        }
        if !typing && pressed(Modifiers::NONE, Key::Space) {
            self.open = !self.open;
        }
        if !typing && self.open && pressed(Modifiers::NONE, Key::Escape) {
            self.open = false;
        }
        if pressed(Modifiers::COMMAND, Key::D) {
            self.toggle_dismissed();
        }
        if typing && pressed(Modifiers::NONE, Key::Escape) {
            self.filter.clear();
            self.refilter();
            ctx.memory_mut(|m| m.surrender_focus(filter));
        }
        if pressed(Modifiers::NONE, Key::ArrowDown) || (!typing && pressed(Modifiers::NONE, Key::J))
        {
            self.step(1);
        }
        if pressed(Modifiers::NONE, Key::ArrowUp) || (!typing && pressed(Modifiers::NONE, Key::K)) {
            self.step(-1);
        }
    }

    /// The queue's own actions. What acts on one pull request sits in its row and in its header.
    pub fn toolbar(&mut self, ui: &mut Ui) {
        if ui
            .button("⟳  Sync")
            .on_hover_text("Fetch the review queue from GitHub now (⌘R)")
            .clicked()
        {
            self.sync();
        }
        ui.separator();
        if ui
            .button("⬆")
            .on_hover_text("Select the previous pull request (Up or K)")
            .clicked()
        {
            self.step(-1);
        }
        if ui
            .button("⬇")
            .on_hover_text("Select the next pull request (Down or J)")
            .clicked()
        {
            self.step(1);
        }
        let details = ui.add_enabled(
            self.current().is_some(),
            Button::new("Details").selected(self.open),
        );
        if details
            .on_hover_text(
                "Show or hide the selected pull request's brief, review and diff (Space)",
            )
            .clicked()
        {
            self.open = !self.open;
        }
    }

    pub fn status(&self, ui: &mut Ui) {
        let (shown, all) = (self.visible.len(), self.prs.len());
        ui.label(small(if shown == all {
            format!("{all} pull requests")
        } else {
            format!("{shown} of {all} pull requests")
        }));
        ui.separator();
        let sync = match (&self.status.error, self.status.at) {
            (Some(error), _) => format!("GitHub sync failed: {error}"),
            (None, 0) => "Waiting for the first GitHub sync".into(),
            (None, at) => match now().saturating_sub(at) / 60 {
                0 => "Synced with GitHub just now".into(),
                minutes => format!("Synced with GitHub {minutes} min ago"),
            },
        };
        ui.add(Label::new(small(sync)).truncate());
    }

    pub fn list(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.;
        let mut changed = false;
        bar(ui, 32., |ui| {
            let field = TextEdit::singleline(&mut self.filter)
                .id(Id::new("filter"))
                .hint_text("Filter pull requests")
                .desired_width(f32::INFINITY);
            let hint = "Filter by title, repository, number or author (⌘F)";
            changed = ui.add(field).on_hover_text(hint).changed();
        });
        if changed {
            self.refilter();
        }
        let selected = self.selected.clone();
        let mut clicked = None;
        let mut quick = None;
        let mut toggle = false;
        let total = self.items.last().map_or(0., |(top, _)| *top);
        let mut area = ScrollArea::vertical().auto_shrink(false);
        if self.bench {
            let t = ui.input(|i| i.time) as f32;
            area = area.vertical_scroll_offset(t * 4000. % total.max(1.));
        }
        area.show_viewport(ui, |ui, view| {
            ui.set_height(total);
            let origin = ui.max_rect().min;
            let width = ui.available_width();
            // Only the items that cross the visible band are laid out and painted.
            let first = self
                .items
                .partition_point(|(top, _)| *top + LIST_ROW < view.top());
            for (top, item) in &self.items[first..] {
                if *top > view.bottom() {
                    break;
                }
                let at = origin + vec2(0., *top);
                match *item {
                    Item::Header(title, count) => {
                        let rect = Rect::from_min_size(at, vec2(width, LIST_HEADER));
                        let folded = title == "Dismissed";
                        let sense = if folded {
                            Sense::click()
                        } else {
                            Sense::hover()
                        };
                        let header = ui.interact(rect, ui.id().with(title), sense);
                        ui.painter().rect_filled(rect, 0, Color32::from_gray(222));
                        let mark = match (folded, self.show_dismissed) {
                            (false, _) => "",
                            (true, true) => "▾ ",
                            (true, false) => "▸ ",
                        };
                        let text = format!("{mark}{title}   {count}");
                        ui.painter().text(
                            rect.left_center() + vec2(12., 0.),
                            Align2::LEFT_CENTER,
                            text,
                            bold_font(11.5),
                            MUTED,
                        );
                        toggle |= header
                            .on_hover_text(if folded {
                                "Show or hide dismissed pull requests"
                            } else {
                                ""
                            })
                            .clicked();
                    }
                    Item::Pr(i) => {
                        let pr = &self.prs[i];
                        let rect = Rect::from_min_size(at, vec2(width, LIST_ROW));
                        let chosen = selected.as_ref() == Some(&pr.url);
                        if chosen && self.follow {
                            ui.scroll_to_rect(rect, None);
                        }
                        let mine = state(pr, &self.actions);
                        let (row, asked) = list_row(
                            ui,
                            rect,
                            pr,
                            &self.texts[i],
                            mine,
                            self.avatars.get(&pr.author),
                            chosen,
                            self.dismissed.contains(&pr.url),
                        );
                        if row.clicked() {
                            clicked = Some(pr.url.clone());
                        }
                        if let Some(asked) = asked {
                            quick = Some((pr.url.clone(), asked));
                        }
                    }
                    Item::End => {}
                }
            }
        });
        self.follow = false;
        if clicked.is_some() {
            self.select(clicked);
            self.follow = false;
            self.open = true;
        }
        if toggle {
            self.show_dismissed = !self.show_dismissed;
            self.refilter();
        }
        match quick {
            Some((url, Quick::Stamp)) => self.stamping = Some(url),
            Some((url, Quick::Dismiss)) => self.dismiss(url),
            Some((url, Quick::Review)) => {
                self.select(Some(url));
                self.follow = false;
                self.open = true;
            }
            None => {}
        }
    }

    pub fn detail(&mut self, ui: &mut Ui) {
        let Some(pr) = self.position().map(|at| &self.prs[self.visible[at]]) else {
            let (title, hint) = match (&self.status.error, self.prs.is_empty(), self.status.at) {
                (_, false, _) => ("No matching pull requests", String::new()),
                (Some(error), ..) => ("Could not reach GitHub", error.clone()),
                (None, _, 0) => (
                    "Fetching your review queue",
                    "The first sync with GitHub is running.".into(),
                ),
                _ => (
                    "No pull requests are waiting for your review",
                    String::new(),
                ),
            };
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() / 2. - 24.);
                ui.label(bold(title, 15.));
                ui.add_space(4.);
                ui.label(small(hint));
            });
            return;
        };
        ui.spacing_mut().item_spacing.y = 0.;
        // What the buttons ask for, applied once `pr` is no longer borrowed.
        let (mut stamp, mut start, mut hide, mut again, mut close) =
            (false, false, false, false, false);
        let stamp_name = match self.picked.iter().filter(|on| **on).count() {
            0 => "✔  Stamp".to_owned(),
            1 => "✔  Stamp and Post 1 Comment".to_owned(),
            n => format!("✔  Stamp and Post {n} Comments"),
        };
        let reviewed = latest(pr, &self.actions).is_some();
        Frame::NONE
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    end(ui, |ui| {
                        close = ui
                            .button("🗙")
                            .on_hover_text("Close this pane (Esc)")
                            .clicked();
                        // The title gives way to the button, never the other way round.
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("#{}", pr.number))
                                    .size(16.)
                                    .color(MUTED),
                            );
                            ui.add(Label::new(bold(&pr.title, 17.)).truncate());
                        });
                    });
                });
                ui.add_space(4.);
                {
                    // Two lines of fixed height, each truncating, so a narrow pane never clips them.
                    let files = if pr.files == 1 { "file" } else { "files" };
                    let facts = format!(
                        "{}   ·   {}   ·   {} → {}   ·   +{}  −{}  in {} {files}",
                        pr.author, pr.repo, pr.head, pr.base, pr.additions, pr.deletions, pr.files
                    );
                    ui.add(Label::new(small(facts)).truncate());
                    ui.add_space(3.);
                    if let Some(text) = self.position().map(|at| &self.texts[self.visible[at]]) {
                        ui.horizontal(|ui| {
                            if let Some((tone, meaning)) = text.checks {
                                ui.label(small(format!("{meaning}  ·")).color(tone.color()));
                            }
                            ui.label(small(&text.standing).color(tone_or_ink(text.tone)));
                            let rest =
                                format!("·  {}  ·  waiting {}", text.threads, age(pr.waiting));
                            ui.add(Label::new(small(rest)).truncate());
                        });
                    }
                }
                // This pull request's actions, grouped: decide, look further, set aside.
                ui.add_space(8.);
                // Wraps onto a second line when the pane is narrow, so nothing runs past its edge.
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6., 6.);
                    let button = ui.add_enabled(!reviewed, Button::new(&stamp_name));
                    stamp |= button
                        .on_hover_text("Approve this pull request on GitHub, after you confirm, with any agent comments you ticked")
                        .on_disabled_hover_text("You already reviewed this commit")
                        .clicked();
                    start |= ui
                        .button("💬  Review…")
                        .on_hover_text("Request changes, comment, or approve with a note (⌘Return)")
                        .clicked();
                    ui.separator();
                    again = ui
                        .button("🔄  Review Again")
                        .on_hover_text("Have the agents review this pull request again")
                        .clicked();
                    if ui
                        .button("↗  Open on GitHub")
                        .on_hover_text(&pr.url)
                        .clicked()
                    {
                        ui.ctx().open_url(OpenUrl::new_tab(&pr.url));
                    }
                    ui.separator();
                    let gone = self.dismissed.contains(&pr.url);
                    hide = ui
                        .button(if gone { "↩  Restore" } else { "🚫  Dismiss" })
                        .on_hover_text(if gone {
                            "Bring this pull request back into the queue (⌘D)"
                        } else {
                            "Hide this pull request from the queue without reviewing it (⌘D)"
                        })
                        .clicked();
                });
            });
        // What the review banner's buttons ask for, applied once `pr` is no longer borrowed.
        let mut retry = None;
        let mut discard = None;
        if let Some(action) = latest(pr, &self.actions) {
            let fill = match action.state {
                Sent::Failed(_) => Color32::from_rgb(255, 232, 230),
                _ => Color32::from_rgb(255, 249, 224),
            };
            Frame::NONE
                .fill(fill)
                .inner_margin(Margin::symmetric(14, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (title, note) = match &action.state {
                            Sent::Pending => (verb_done(action.verb), "Sending to GitHub…"),
                            Sent::Confirmed => (verb_done(action.verb), "Sent to GitHub"),
                            Sent::Failed(reason) => ("Review not sent", reason.as_str()),
                        };
                        ui.label(bold(title, 12.));
                        ui.separator();
                        ui.add(Label::new(small(note)).truncate());
                        if matches!(action.state, Sent::Failed(_)) {
                            end(ui, |ui| {
                                if ui.button("Discard").clicked() {
                                    discard = Some(action.key());
                                }
                                if ui.button("Try Again").clicked() {
                                    retry = Some((action.verb, action.body.clone()));
                                }
                            });
                        }
                    });
                    if !action.body.is_empty() {
                        ui.add_space(3.);
                        ui.label(&action.body);
                    }
                });
        }
        let mut flip = None;
        let mut tab = self.tab;
        bar(ui, 30., |ui| {
            ui.add_space(8.);
            ui.selectable_value(&mut tab, Tab::Review, "Review");
            ui.selectable_value(&mut tab, Tab::Description, "Description");
            ui.selectable_value(&mut tab, Tab::Diff, "Diff");
            let comments = match pr.comments {
                0 => "Comments".to_owned(),
                n => format!("Comments ({n})"),
            };
            ui.selectable_value(&mut tab, Tab::Comments, comments);
        });
        // A scrolling page of text, for every tab but the diff.
        let page = |ui: &mut Ui, id: &str, add: &mut dyn FnMut(&mut Ui)| {
            let mut area = ScrollArea::vertical()
                .id_salt((id, &pr.url))
                .auto_shrink(false);
            if let Some(down) = self.scroll {
                area = area.vertical_scroll_offset(down);
            }
            area.show(ui, |ui| {
                Frame::NONE
                    .inner_margin(Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 4.;
                        add(ui);
                    });
            });
        };
        match tab {
            // In reading order: the brief, the agents' review, then what to do about it.
            Tab::Review => page(ui, "review", &mut |ui| {
                match &self.review {
                    Some(review) => {
                        if !review.brief.is_empty() {
                            ui.label(bold("Brief", 14.));
                            markdown(ui, &review.brief);
                            ui.add_space(10.);
                            ui.separator();
                            ui.add_space(6.);
                        }
                        ui.label(bold("Review", 14.));
                        let verdict = self
                            .position()
                            .and_then(|at| self.texts[self.visible[at]].triage.as_ref());
                        if let Some((tone, verdict)) = verdict {
                            ui.label(bold(verdict, 12.).color(tone.color()));
                        }
                        markdown(ui, &review.summary);
                        for (at, comment) in review.comments.iter().enumerate() {
                            ui.add_space(4.);
                            ui.horizontal_top(|ui| {
                                let mut on = self.picked.get(at).copied().unwrap_or(false);
                                let tick = ui.checkbox(&mut on, "");
                                if tick
                                    .on_hover_text("Post this comment with your review")
                                    .changed()
                                {
                                    flip = Some(at);
                                }
                                let place = format!("{}:{}", comment.path, comment.line);
                                ui.label(small(place).monospace().color(INK));
                                ui.label(small(&comment.severity).color(AMBER));
                            });
                            markdown(ui, &comment.body);
                        }
                    }
                    None => {
                        drop(ui.label(small("The agents have not reviewed this pull request yet.")))
                    }
                }
                ui.add_space(10.);
                ui.separator();
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    let button = ui.add_enabled(!reviewed, Button::new(&stamp_name));
                    stamp |= button
                        .on_hover_text(
                            "Approve this pull request on GitHub, after you confirm, with the ticked comments",
                        )
                        .clicked();
                    start |= ui
                        .button("💬  Review…")
                        .on_hover_text("Request changes, comment, or approve with a note (⌘Return)")
                        .clicked();
                });
            }),
            Tab::Description => page(ui, "description", &mut |ui| {
                if pr.body.is_empty() {
                    ui.label(small("This pull request has no description."));
                } else {
                    ui.label(&pr.body);
                }
            }),
            Tab::Comments => page(ui, "comments", &mut |ui| match &self.threads {
                None => drop(ui.label(small("Fetching comments from GitHub…"))),
                Some(tm2_core::Threads {
                    error: Some(error), ..
                }) => drop(ui.label(RichText::new(error).color(AMBER))),
                Some(found) if found.threads.is_empty() => {
                    drop(ui.label(small("Nobody has commented on the code yet.")))
                }
                Some(found) => {
                    let open = found.threads.iter().filter(|t| !t.resolved).count();
                    ui.label(small(format!(
                        "{open} open  ·  {} resolved",
                        found.threads.len() - open
                    )));
                    ui.add_space(6.);
                    // Open threads first: they are the ones still waiting on someone.
                    let mut threads: Vec<_> = found.threads.iter().collect();
                    threads.sort_by_key(|t| t.resolved);
                    for thread in threads {
                        thread_card(ui, thread);
                        ui.add_space(10.);
                    }
                }
            }),
            Tab::Diff => match &self.diff {
                Some(Ok(diff)) if !diff.rows.is_empty() => {
                    let comments = self.review.as_ref().map_or(&[][..], |r| &r.comments);
                    diff_view(ui, pr, diff, self.bench, &self.marks, comments)
                }
                other => {
                    let note = match other {
                        Some(Ok(_)) => "This pull request has no text changes to show.",
                        Some(Err(reason)) => reason,
                        None => "Fetching the diff…",
                    };
                    Frame::NONE
                        .inner_margin(Margin::symmetric(14, 12))
                        .show(ui, |ui| {
                            ui.label(small(note));
                        });
                }
            },
        }
        // Comments are fetched when their tab is first shown for this pull request.
        if tab == Tab::Comments
            && (self.tab != tab || !self.asked_threads)
            && let Some(url) = self.selected.clone()
        {
            self.asked_threads = true;
            self.loader.asks.send(Ask::Threads(url)).ok();
        }
        self.tab = tab;
        if let Some(on) = flip.and_then(|at: usize| self.picked.get_mut(at)) {
            *on = !*on;
        }
        if let Some((verb, body)) = retry {
            self.act(verb, body);
        }
        if stamp {
            self.stamping = self.selected.clone();
        }
        if start {
            self.start_review();
        }
        if hide {
            self.toggle_dismissed();
        }
        if again {
            self.rereview();
        }
        if close {
            self.open = false;
        }
        if let Some(key) = discard {
            self.actions.retain(|a| a.key() != key);
            self.loader.asks.send(Ask::Discard(key)).ok();
        }
    }

    /// Asks before a Stamp approves: one click on a row must not review a colleague's work by accident.
    fn confirm_stamp(&mut self, ctx: &Context) {
        let Some(url) = self.stamping.clone() else {
            return;
        };
        let Some(pr) = self.prs.iter().find(|pr| pr.url == url) else {
            self.stamping = None; // it left the queue while the dialog was open
            return;
        };
        // Ticked agent comments belong to the open pull request only.
        let ticked = match self.selected.as_ref() == Some(&url) {
            true => self.picked.iter().filter(|on| **on).count(),
            false => 0,
        };
        let mut approve = false;
        let modal = Modal::new("stamp".into())
            .frame(Frame::window(&ctx.style()).inner_margin(18))
            .show(ctx, |ui| {
                ui.set_width(420.);
                ui.label(bold(format!("Approve #{}?", pr.number), 16.));
                ui.add(Label::new(&pr.title).wrap());
                ui.label(small(format!("{}  ·  by {}", pr.repo, pr.author)));
                ui.add_space(6.);
                let what = match ticked {
                    0 => "Your approval is posted on GitHub.".to_owned(),
                    1 => "Your approval and 1 ticked agent comment are posted on GitHub.".into(),
                    n => {
                        format!("Your approval and {n} ticked agent comments are posted on GitHub.")
                    }
                };
                ui.label(small(what));
                ui.add_space(12.);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                    end(ui, |ui| {
                        let stamp = ui.button("✔  Stamp");
                        let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                        approve = stamp.on_hover_text("Approve (Return)").clicked() || enter;
                    });
                });
            });
        if approve {
            self.act_on(&url, Verb::Approve, String::new());
        }
        if approve || modal.should_close() {
            self.stamping = None;
        }
    }

    /// The review dialog. Drawn after the panels so it sits above them.
    pub fn dialog(&mut self, ctx: &Context) {
        self.confirm_stamp(ctx);
        let Some((mut verb, mut body)) = self.draft.take() else {
            return;
        };
        let Some(pr) = self.current() else {
            return;
        };
        let ticked = self.picked.iter().filter(|on| **on).count();
        let mut submit = false;
        let modal = Modal::new("review".into())
            .frame(Frame::window(&ctx.style()).inner_margin(18))
            .show(ctx, |ui| {
                ui.set_width(440.);
                ui.label(bold(format!("Review #{}", pr.number), 16.));
                ui.add(Label::new(small(&pr.title)).truncate());
                ui.add_space(10.);
                ui.radio_value(&mut verb, Verb::Approve, "Approve");
                ui.radio_value(&mut verb, Verb::RequestChanges, "Request changes");
                ui.radio_value(&mut verb, Verb::Comment, "Comment only");
                ui.add_space(6.);
                let note = TextEdit::multiline(&mut body)
                    .hint_text(if verb == Verb::Approve {
                        "Note (optional)"
                    } else {
                        "What should change?"
                    })
                    .desired_rows(5)
                    .desired_width(f32::INFINITY);
                let note = ui.add(note);
                if ui.memory(|m| m.focused().is_none()) {
                    note.request_focus(); // type at once, but leave Tab free to reach the buttons
                }
                if ticked > 0 {
                    let noun = if ticked == 1 { "comment" } else { "comments" };
                    ui.label(small(format!(
                        "{ticked} ticked agent {noun} will be posted with it."
                    )));
                }
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                    end(ui, |ui| {
                        // GitHub rejects these two without a body.
                        let ready = verb == Verb::Approve || !body.trim().is_empty();
                        let send = ui.add_enabled(ready, Button::new("Submit Review"));
                        let chord = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
                        if ready && (send.on_hover_text("Submit (⌘Return)").clicked() || chord) {
                            submit = true;
                            ui.close();
                        }
                    });
                });
            });
        if submit {
            self.act(verb, body.trim().to_owned());
        } else if !modal.should_close() {
            self.draft = Some((verb, body));
        }
    }
}

fn latest<'a>(pr: &Pr, actions: &'a [Action]) -> Option<&'a Action> {
    let mine = |a: &&Action| a.url == pr.url && a.sha == pr.sha;
    actions.iter().filter(mine).max_by_key(|a| a.at)
}

fn verb_done(verb: Verb) -> &'static str {
    match verb {
        Verb::Approve => "Approved",
        Verb::RequestChanges => "Changes requested",
        Verb::Comment => "Commented",
    }
}

/// What the user's own review did to a pull request, shown from the moment it is made.
fn state(pr: &Pr, actions: &[Action]) -> Option<&'static str> {
    latest(pr, actions).map(|action| match action.state {
        Sent::Failed(_) => "Review not sent",
        _ => verb_done(action.verb),
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Review,
    Description,
    Diff,
    Comments,
}

/// What a list row's own buttons ask for.
enum Quick {
    Stamp,
    Review,
    Dismiss,
}

enum Item {
    Header(&'static str, usize),
    /// Index into `prs`.
    Pr(usize),
    /// Marks the bottom of the list, for its total height.
    End,
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Good,
    Bad,
    Wait,
    Info,
    Plain,
}

impl Tone {
    fn color(self) -> Color32 {
        match self {
            Tone::Good => Color32::from_rgb(28, 128, 64),
            Tone::Bad => Color32::from_rgb(190, 48, 40),
            Tone::Wait => AMBER,
            Tone::Info => BLUE,
            Tone::Plain => MUTED,
        }
    }
}

/// The words of one list row, worked out once per sync and reused every frame.
struct RowText {
    /// Where GitHub's reviews stand, such as "2 approved".
    standing: String,
    tone: Tone,
    /// "1/3 reviewed · 12 comments · 3 open · 2 resolved"
    threads: String,
    /// Who was asked and who reviewed, for the tooltip.
    people: String,
    checks: Option<(Tone, &'static str)>,
    /// The agents' verdict, such as "Needs you  ·  Feature".
    triage: Option<(Tone, String)>,
}

impl RowText {
    fn of(pr: &Pr, triage: Option<&Triage>) -> Self {
        let has = |state: &str| pr.reviews.iter().any(|(_, s)| s == state);
        let approvals = pr.reviews.iter().filter(|(_, s)| s == "APPROVED").count();
        let decision = pr.decision.as_deref();
        let (standing, tone) = if has("CHANGES_REQUESTED") || decision == Some("CHANGES_REQUESTED")
        {
            ("Changes requested".into(), Tone::Bad)
        } else if decision == Some("APPROVED") {
            ("Approved".into(), Tone::Good)
        } else if approvals > 0 {
            (format!("{approvals} approved"), Tone::Good)
        } else if !pr.reviews.is_empty() {
            ("Commented".into(), Tone::Wait)
        } else {
            ("No reviews".into(), Tone::Plain)
        };
        // Someone asked again after reviewing is in both lists, so count each person once.
        let mut asked: Vec<&str> = pr.requested.iter().map(String::as_str).collect();
        asked.extend(pr.reviews.iter().map(|(login, _)| login.as_str()));
        asked.sort_unstable();
        asked.dedup();
        let mut threads = format!("{}/{} reviewed", pr.reviews.len(), asked.len());
        threads += &match pr.comments {
            0 => "  ·  No comments".into(),
            1 => "  ·  1 comment".into(),
            n => format!("  ·  {n} comments"),
        };
        if pr.open > 0 {
            threads += &format!("  ·  {} open", pr.open);
        }
        if pr.resolved > 0 {
            threads += &format!("  ·  {} resolved", pr.resolved);
        }
        let reviewed: Vec<String> = pr
            .reviews
            .iter()
            .map(|(login, state)| format!("{login} ({})", state.to_lowercase().replace('_', " ")))
            .collect();
        let people = format!(
            "Requested: {}\n{}\n{} review comments in {} threads: {} unresolved, {} resolved",
            if asked.is_empty() {
                "nobody".into()
            } else {
                asked.join(", ")
            },
            if reviewed.is_empty() {
                "No reviews yet".into()
            } else {
                format!("Reviewed: {}", reviewed.join(", "))
            },
            pr.comments,
            pr.threads,
            pr.open,
            pr.resolved,
        );
        let checks = match pr.checks.as_deref() {
            Some("SUCCESS") => Some((Tone::Good, "CI passed")),
            Some("FAILURE" | "ERROR") => Some((Tone::Bad, "CI failed")),
            Some("PENDING" | "EXPECTED") => Some((Tone::Wait, "CI running")),
            _ => None,
        };
        let mut people = people;
        let triage = triage.map(|t| {
            if !t.why.is_empty() {
                people = format!("{}\n{people}", t.why);
            }
            let kind = match t.kind.as_str() {
                "ui" => "UI".into(),
                "bugfix" => "Bug fix".into(),
                "critical" => "Critical flow".into(),
                "other" | "" => "Unclassified".into(),
                kind => format!("{}{}", kind[..1].to_uppercase(), &kind[1..]),
            };
            match (&t.error, t.attention.as_str()) {
                (Some(error), _) => {
                    people = format!("{error}\n{people}");
                    (Tone::Bad, "Review failed".into())
                }
                (None, "stamp") => (Tone::Good, format!("Safe to stamp  ·  {kind}")),
                _ => (Tone::Info, format!("Needs you  ·  {kind}")),
            }
        });
        Self {
            standing,
            tone,
            threads,
            people,
            checks,
            triage,
        }
    }
}

/// How long ago, in the largest whole unit: "12m", "3h", "5d".
fn age(since: u64) -> String {
    let minutes = (now().saturating_sub(since) / 60).max(1);
    match minutes {
        0..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    }
}

#[allow(clippy::too_many_arguments)]
fn list_row(
    ui: &mut Ui,
    rect: Rect,
    pr: &Pr,
    text: &RowText,
    mine: Option<&str>,
    avatar: Option<&TextureHandle>,
    selected: bool,
    dismissed: bool,
) -> (Response, Option<Quick>) {
    let row = ui.interact(rect, ui.id().with(&pr.url), Sense::click());
    let painter = ui.painter().clone();
    let (fg, meta) = if selected {
        (PAPER, PAPER)
    } else {
        (INK, MUTED)
    };
    let tint = |tone: Tone| if selected { PAPER } else { tone.color() };
    painter.rect_filled(rect, 0, if selected { BLUE } else { SIDE });

    // Author picture, or their initial until it arrives.
    let face = Rect::from_min_size(rect.min + vec2(10., 9.), Vec2::splat(AVATAR));
    match avatar {
        Some(texture) => {
            Image::new(texture)
                .corner_radius(AVATAR / 2.)
                .paint_at(ui, face);
        }
        None => {
            painter.circle_filled(face.center(), AVATAR / 2., Color32::from_gray(200));
            let initial = pr
                .author
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            painter.text(
                face.center(),
                Align2::CENTER_CENTER,
                initial,
                bold_font(12.),
                PAPER,
            );
        }
    }

    let mut inner = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(
        rect.min + vec2(10. + AVATAR + 9., 7.),
        rect.max - vec2(10., 6.),
    )));
    inner.spacing_mut().item_spacing = vec2(5., 3.);
    let label = |ui: &mut Ui, text: RichText| ui.add(Label::new(text).truncate().selectable(false));
    // Right-hand facts are placed first, so the left text truncates before reaching them.
    let line = |ui: &mut Ui, right: &mut dyn FnMut(&mut Ui), left: &mut dyn FnMut(&mut Ui)| {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            right(ui);
            ui.with_layout(Layout::left_to_right(Align::Min), left);
        });
    };

    // Line 1: CI state and title; size on the right.
    line(
        &mut inner,
        &mut |ui| {
            label(ui, small(age(pr.waiting)).color(meta)).on_hover_text("Waiting for your review");
            label(
                ui,
                small(format!("−{}", pr.deletions)).color(tint(Tone::Bad)),
            );
            label(
                ui,
                small(format!("+{}", pr.additions)).color(tint(Tone::Good)),
            );
        },
        &mut |ui| {
            if let Some((tone, meaning)) = text.checks {
                let (dot, _) = ui.allocate_exact_size(vec2(9., 16.), Sense::hover());
                let center = dot.center();
                // Shape as well as color: a disc passed, a square failed, a ring is running.
                match tone {
                    Tone::Good => ui.painter().circle_filled(center, 4., tint(tone)),
                    Tone::Bad => ui.painter().rect_filled(
                        Rect::from_center_size(center, Vec2::splat(7.)),
                        1,
                        tint(tone),
                    ),
                    _ => ui.painter().circle_stroke(center, 3.5, (1.5, tint(tone))),
                };
                ui.interact(dot, ui.id().with(("ci", &pr.url)), Sense::hover())
                    .on_hover_text(meaning);
            }
            let title = bold(&pr.title, 13.).color(if pr.draft && !selected { MUTED } else { fg });
            label(ui, title);
        },
    );
    // Lines 2 and 3 on the left; the row's own buttons on the right, placed first so the text truncates before them.
    let mut quick = None;
    inner.with_layout(Layout::right_to_left(Align::Center), |ui| {
        // A narrow list, beside the open pane, keeps only the icons; the tooltips name them.
        let wide = rect.width() >= 600.;
        let word = |icon: &str, name: &str| {
            let text = if wide {
                format!("{icon}  {name}")
            } else {
                icon.to_owned()
            };
            RichText::new(text).size(11.5)
        };
        // Stamp needs the agents' go-ahead; anything else goes through Review.
        let safe = matches!(text.triage, Some((Tone::Good, _)));
        let stamp = match selected {
            _ if !safe => Button::new(word("✔", "Stamp")),
            true => Button::new(word("✔", "Stamp").color(BLUE)).fill(PAPER),
            false => Button::new(word("✔", "Stamp").color(PAPER)).fill(BLUE),
        };
        let stamp = ui.add_enabled(safe && mine.is_none() && !dismissed, stamp);
        let why = match (mine, safe) {
            (Some(_), _) => "You already reviewed this commit",
            (None, true) => "This pull request is dismissed",
            (None, false) => "The review agent has not marked this safe to stamp. Use Review.",
        };
        if stamp
            .on_hover_text("Approve on GitHub, after you confirm")
            .on_disabled_hover_text(why)
            .clicked()
        {
            quick = Some(Quick::Stamp);
        }
        let review = ui.add(Button::new(word("👁", "Review")));
        if review
            .on_hover_text("Open the brief, the agents' review and the diff beside the list")
            .clicked()
        {
            quick = Some(Quick::Review);
        }
        let (icon, name, hint) = match dismissed {
            true => ("↩", "Restore", "Bring it back into the queue"),
            false => (
                "🚫",
                "Dismiss",
                "Hide it from the queue without reviewing. Restore it from the Dismissed group.",
            ),
        };
        if ui
            .add(Button::new(word(icon, name)))
            .on_hover_text(hint)
            .clicked()
        {
            quick = Some(Quick::Dismiss);
        }
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            // Line 2: draft, your own review or the agents' verdict, where it lives.
            ui.horizontal(|ui| {
                if pr.draft {
                    label(ui, small("Draft  ·").color(meta));
                }
                if let Some(mine) = mine {
                    label(ui, small(format!("{mine}  ·")).color(tint(Tone::Good)));
                } else if let Some((tone, verdict)) = &text.triage {
                    label(
                        ui,
                        small(format!("{verdict}  ·")).color(tint(*tone)).strong(),
                    );
                }
                label(
                    ui,
                    small(format!("{} #{}  ·  {}", pr.repo, pr.number, pr.author)).color(meta),
                );
            });
            // Line 3: where reviews stand and the comment threads.
            ui.horizontal(|ui| {
                label(ui, small(&text.standing).color(tint(text.tone)));
                let threads = small(format!("·  {}", text.threads));
                label(
                    ui,
                    threads.color(if pr.open > 0 && !selected { INK } else { meta }),
                );
            });
        });
    });

    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        (1., Color32::from_gray(207)),
    );
    if row.hovered() && !selected {
        painter.rect_stroke(rect, 0, (1., BLUE), StrokeKind::Inside);
    }
    row.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, &pr.title)
    });
    (row.on_hover_text(&text.people), quick)
}

/// Where each agent comment sits in the diff: (row it follows, comment), sorted by row.
/// Comments whose file or line is not in the diff are left out; they still show in the summary.
fn place(diff: &Diff, comments: &[tm2_core::triage::Comment]) -> Vec<(usize, usize)> {
    let mut marks = Vec::new();
    let mut file = "";
    for (at, row) in diff.rows.iter().enumerate() {
        match row.kind {
            Kind::File => file = diff.text(row),
            Kind::Add | Kind::Context => {
                let here = |c: &tm2_core::triage::Comment| {
                    c.line == row.new && file.ends_with(c.path.as_str())
                };
                marks.extend(
                    comments
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| here(c))
                        .map(|(i, _)| (at, i)),
                );
            }
            _ => {}
        }
    }
    marks
}

fn diff_view(
    ui: &mut Ui,
    pr: &Pr,
    diff: &Diff,
    bench: bool,
    marks: &[(usize, usize)],
    comments: &[tm2_core::triage::Comment],
) {
    let mono = FontId::monospace(12.);
    let painter = ui.painter().clone();
    let char_width = painter
        .layout_no_wrap("m".into(), mono.clone(), INK)
        .size()
        .x;
    let width = GUTTER + diff.widest as f32 * char_width + 24.;
    let mut area = ScrollArea::both().id_salt(&pr.url).auto_shrink(false);
    if bench {
        let t = ui.input(|i| i.time) as f32;
        area = area.vertical_scroll_offset(t * 4000. % (diff.rows.len() as f32 * DIFF_ROW));
    }
    area.show_rows(ui, DIFF_ROW, diff.rows.len() + marks.len(), |ui, range| {
        let width = width.max(ui.available_width());
        // The scroll area's own painter: it clips to the area, so rows never draw over the tabs above.
        let painter = ui.painter().clone();
        for shown in range {
            // Comment i is drawn on the line after its row, so it sits at row + i + 1.
            let before = marks
                .iter()
                .enumerate()
                .take_while(|(i, (row, _))| row + i + 1 < shown)
                .count();
            if let Some((_, comment)) = marks
                .get(before)
                .filter(|(row, _)| row + before + 1 == shown)
            {
                let comment = &comments[*comment];
                let (rect, hover) = ui.allocate_exact_size(vec2(width, DIFF_ROW), Sense::hover());
                painter.rect_filled(rect, 0, Color32::from_rgb(255, 244, 214));
                painter.rect_filled(Rect::from_min_size(rect.min, vec2(3., DIFF_ROW)), 0, AMBER);
                let line = format!(
                    "{}: {}",
                    comment.severity,
                    comment.body.lines().next().unwrap_or("")
                );
                let at = pos2(rect.left() + GUTTER, rect.center().y);
                painter.with_clip_rect(rect).text(
                    at,
                    Align2::LEFT_CENTER,
                    line,
                    FontId::proportional(12.),
                    INK,
                );
                hover.on_hover_text(&comment.body);
                continue;
            }
            let row = &diff.rows[shown - before];
            let (rect, _) = ui.allocate_exact_size(vec2(width, DIFF_ROW), Sense::hover());
            let y = rect.center().y;
            let text = diff.text(row);
            let number = |n: u32, x: f32| {
                if n > 0 {
                    let at = pos2(rect.left() + x, y);
                    painter.text(at, Align2::RIGHT_CENTER, n, FontId::monospace(11.), MUTED);
                }
            };
            match row.kind {
                Kind::File => {
                    painter.rect_filled(rect, 0, Color32::from_gray(232));
                    painter.hline(rect.x_range(), rect.top() + 0.5, (1., LINE));
                    let at = pos2(rect.left() + 10., y);
                    painter.text(at, Align2::LEFT_CENTER, text, bold_font(12.), INK);
                }
                Kind::Hunk => {
                    painter.rect_filled(rect, 0, STRIPE);
                    let at = pos2(rect.left() + GUTTER, y);
                    painter.text(at, Align2::LEFT_CENTER, text, mono.clone(), MUTED);
                }
                kind => {
                    let (fill, sign) = match kind {
                        Kind::Add => (Color32::from_rgb(224, 244, 227), "+"),
                        Kind::Del => (Color32::from_rgb(255, 232, 230), "-"),
                        _ => (PAPER, ""),
                    };
                    painter.rect_filled(rect, 0, fill);
                    number(row.old, 36.);
                    number(row.new, 72.);
                    let at = pos2(rect.left() + GUTTER - 14., y);
                    painter.text(at, Align2::LEFT_CENTER, sign, mono.clone(), MUTED);
                    let at = pos2(rect.left() + GUTTER, y);
                    painter.text(at, Align2::LEFT_CENTER, text, mono.clone(), INK);
                }
            }
        }
    });
}

fn tone_or_ink(tone: Tone) -> Color32 {
    if tone == Tone::Plain {
        INK
    } else {
        tone.color()
    }
}

/// One review thread: where it is and whether it is settled, then each comment under its author.
fn thread_card(ui: &mut Ui, thread: &tm2_core::Thread) {
    let edge = Color32::from_rgb(222, 228, 236);
    Frame::NONE
        .stroke(Stroke::new(1_f32, edge))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            Frame::NONE
                .fill(STRIPE)
                .corner_radius(CornerRadius {
                    nw: 6,
                    ne: 6,
                    ..Default::default()
                })
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        // A thread on a whole file, or on a line since changed, has no line.
                        let place = match thread.line {
                            0 => thread.path.clone(),
                            line => format!("{}:{line}", thread.path),
                        };
                        ui.add(Label::new(small(place).monospace().color(INK)).truncate());
                        end(ui, |ui| {
                            let (text, color) = match thread.resolved {
                                true => ("Resolved", MUTED),
                                false => ("Open", AMBER),
                            };
                            ui.label(bold(text, 11.).color(color));
                        });
                    });
                });
            Frame::NONE
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (i, (who, said)) in thread.comments.iter().enumerate() {
                        if i > 0 {
                            ui.add_space(4.);
                            let r = ui.available_rect_before_wrap();
                            ui.painter()
                                .hline(r.x_range(), r.top(), Stroke::new(1_f32, edge));
                            ui.add_space(6.);
                        }
                        let reply = if i == 0 { "" } else { "  replied" };
                        ui.horizontal(|ui| {
                            ui.label(bold(who, 12.));
                            ui.label(small(reply).color(MUTED));
                        });
                        markdown(ui, said);
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_comments_on_their_lines() {
        let diff = Diff::parse(
            "diff --git a/src/x.rs b/src/x.rs\n@@ -1,2 +1,2 @@\n keep\n-old\n+new\n".into(),
        );
        let at = |path: &str, line| tm2_core::triage::Comment {
            path: path.into(),
            line,
            ..Default::default()
        };
        // The second comment names a file that is not in the diff, so it is left out.
        let marks = place(&diff, &[at("src/x.rs", 2), at("other.rs", 2)]);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].1, 0);
        assert_eq!(diff.rows[marks[0].0].new, 2);
    }
}
