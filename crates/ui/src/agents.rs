//! The Agents section: coding agents running in terminals, one per folder and task.
//! The terminals live in tmux (see `tmux.rs`), so they keep running when the window closes.

use crate::data::Ask;
use crate::style::*;
use crate::term::Terminal;
use crate::tmux::Pane;
use eframe::egui::*;
use std::sync::mpsc::Sender;
use tm2_core::{Session, now};

/// What a terminal can run: the agents, or a plain shell.
const AGENTS: [&str; 3] = ["claude", "codex", "shell"];
const RED: Color32 = Color32::from_rgb(190, 48, 40);
/// Output this recent means the agent is working.
const BUSY_SECONDS: u64 = 3;
/// Attached terminals kept open; the agents themselves keep running in tmux either way.
const ATTACHED: usize = 6;

#[derive(Default)]
pub struct Agents {
    selected: Option<String>,
    /// The New Session form, while it is open.
    new: Option<New>,
    /// The form shown in place of a terminal while none is selected.
    blank: Option<New>,
    /// The agent and folder the last session used, offered again in the next form.
    last: Option<(&'static str, String)>,
    /// The Close confirmation is open for the selected session.
    closing: bool,
    /// The new name being typed for the selected session.
    renaming: Option<String>,
    /// Terminals attached to agents' tmux sessions, by session id, oldest first.
    attached: Vec<(String, Terminal)>,
}

struct New {
    /// Empty: named after the first message, or the folder.
    name: String,
    agent: &'static str,
    folder: String,
    message: String,
    /// Work in a new worktree of the folder's repository, on `branch`.
    worktree: bool,
    branch: String,
}

/// Where a session works, with its worktree branch when it has one.
fn place(session: &Session) -> String {
    let folder = session.cwd.rsplit('/').next().unwrap_or("");
    match &session.worktree {
        Some(branch) => format!("worktree {branch}"),
        None => folder.to_owned(),
    }
}

#[derive(PartialEq)]
enum State {
    Failed,
    Starting,
    Ended,
    Exited,
    Working,
    New,
    Idle,
}

fn state(session: &Session, panes: &[Pane]) -> State {
    if session.error.is_some() {
        return State::Failed;
    }
    match panes.iter().find(|p| p.id == session.id) {
        // Just started: tmux has not reported it yet.
        None if now() < session.created + 5 => State::Starting,
        None => State::Ended,
        Some(p) if p.dead => State::Exited,
        Some(p) if now() <= p.activity + BUSY_SECONDS => State::Working,
        Some(p) if p.activity > session.seen => State::New,
        Some(_) => State::Idle,
    }
}

fn label(state: &State) -> &'static str {
    match state {
        State::Failed => "Could not start",
        State::Starting => "Starting",
        State::Ended => "Ended",
        State::Exited => "Exited",
        State::Working => "Working",
        State::New => "New output",
        State::Idle => "Waiting",
    }
}

fn agent_name(session: &Session) -> &str {
    if session.profile.is_empty() {
        "shell"
    } else {
        &session.profile
    }
}

/// Agents with output the user has not seen.
pub fn pending(sessions: &[Session], panes: &[Pane]) -> usize {
    sessions
        .iter()
        .filter(|s| state(s, panes) == State::New)
        .count()
}

/// Folders past sessions used, newest first, then the repositories on this machine.
fn folders(sessions: &[Session], repos: &[String]) -> Vec<String> {
    let mut all: Vec<String> = sessions.iter().map(|s| s.cwd.clone()).collect();
    all.extend(repos.iter().cloned());
    let mut seen = std::collections::HashSet::new();
    all.retain(|f| seen.insert(f.clone()));
    all
}

/// The agent, folder and message fields, shared by the New Session dialog and the empty pane.
fn fields(ui: &mut Ui, new: &mut New, folders: &[String]) -> Option<Response> {
    let mut message = None;
    Grid::new(ui.next_auto_id())
        .num_columns(2)
        .spacing([10., 10.])
        .show(ui, |ui| {
            ui.label("Name");
            ui.add(
                TextEdit::singleline(&mut new.name)
                    .desired_width(f32::INFINITY)
                    .hint_text("Optional. The first message or the folder, if left empty."),
            );
            ui.end_row();
            ui.label("Run");
            ui.horizontal(|ui| {
                for agent in AGENTS {
                    ui.selectable_value(&mut new.agent, agent, agent);
                }
            });
            ui.end_row();
            ui.label("Folder");
            folder_picker(ui, "session folder", &mut new.folder, folders);
            ui.end_row();
            ui.label("");
            ui.horizontal(|ui| {
                let tick = ui.checkbox(&mut new.worktree, "In a new worktree, on branch");
                tick.on_hover_text("A separate checkout of this repository, so the agent's changes stay apart from yours");
                if new.worktree && new.branch.is_empty() {
                    let stamp = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
                    new.branch = format!("tm2/{:x}", stamp & 0xffffff);
                }
                ui.add_enabled(new.worktree, TextEdit::singleline(&mut new.branch).desired_width(180.));
            });
            ui.end_row();
            if new.agent != "shell" {
                ui.label("Message");
                let field = TextEdit::multiline(&mut new.message)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY)
                    .hint_text("Optional. The agent starts on it right away.");
                message = Some(ui.add(field));
                ui.end_row();
            }
        });
    message
}

/// The Start button; ⌘Return in the message starts too.
fn start_button(ui: &mut Ui, new: &New, message: Option<&Response>) -> bool {
    let ready = !new.folder.trim().is_empty() && (!new.worktree || !new.branch.trim().is_empty());
    let chord = message.is_some_and(|m| m.has_focus())
        && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
    let button = ui
        .add_enabled(ready, Button::new("Start"))
        .on_hover_text("⌘Return");
    ready && (button.clicked() || chord)
}

impl Agents {
    /// Starts with a session open; used for screenshots.
    pub fn open(selected: Option<String>) -> Self {
        Self {
            selected,
            ..Self::default()
        }
    }

    /// A form on the agent and folder used last.
    fn fresh(&self) -> New {
        let (agent, folder) = self
            .last
            .clone()
            .unwrap_or_else(|| (AGENTS[0], std::env::var("HOME").unwrap_or_default()));
        New {
            agent,
            folder,
            name: String::new(),
            message: String::new(),
            worktree: false,
            branch: String::new(),
        }
    }

    /// Opens the New Session form.
    pub fn compose(&mut self) {
        self.new = Some(self.fresh());
    }

    fn start(&mut self, new: New, sessions: &mut Vec<Session>, asks: &Sender<Ask>) {
        let folder = new.folder.trim().to_owned();
        let message = new.message.trim().to_owned();
        let name = folder.rsplit('/').next().unwrap_or("").to_owned();
        let session = Session {
            // Unique enough for one person: the time, in nanoseconds.
            id: format!(
                "{:x}",
                std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos())
            ),
            // tmux runs the user's shell when given no program.
            profile: if new.agent == "shell" {
                String::new()
            } else {
                new.agent.into()
            },
            title: match new.name.trim() {
                "" => message.lines().next().map_or(name, str::to_owned),
                typed => typed.to_owned(),
            },
            cwd: folder,
            created: now(),
            ..Session::default()
        };
        self.selected = Some(session.id.clone());
        self.last = Some((new.agent, session.cwd.clone()));
        let branch = new.worktree.then(|| new.branch.trim().to_owned());
        asks.send(Ask::Session(Box::new(session.clone()), message, branch))
            .ok();
        sessions.insert(0, session);
    }

    pub fn toolbar(&mut self, ui: &mut Ui) {
        if ui
            .button("New Session…")
            .on_hover_text("Start Claude, Codex or a shell in a folder")
            .clicked()
        {
            self.compose();
        }
    }

    pub fn status(&self, ui: &mut Ui, sessions: &[Session], panes: &[Pane]) {
        let working = sessions
            .iter()
            .filter(|s| state(s, panes) == State::Working)
            .count();
        let noun = if sessions.len() == 1 {
            "session"
        } else {
            "sessions"
        };
        ui.label(small(format!("{} {noun}", sessions.len())));
        if working > 0 {
            ui.separator();
            ui.label(small(format!("{working} working")));
        }
    }

    pub fn list(
        &mut self,
        ui: &mut Ui,
        sessions: &mut [Session],
        panes: &[Pane],
        asks: &Sender<Ask>,
    ) {
        ui.spacing_mut().item_spacing.y = 0.;
        if sessions.is_empty() {
            ui.add_space(16.);
            ui.label(small("    No sessions yet."));
            return;
        }
        let count = sessions.len();
        ScrollArea::vertical()
            .auto_shrink(false)
            .show_rows(ui, 50., count, |ui, range| {
                for session in &mut sessions[range] {
                    let chosen = self.selected.as_ref() == Some(&session.id);
                    let current = state(session, panes);
                    let fill = if chosen { BLUE } else { SIDE };
                    let (ink, dim) = if chosen {
                        (Color32::WHITE, Color32::WHITE)
                    } else {
                        (INK, MUTED)
                    };
                    let rect = row(ui, 50., fill, |ui| {
                        // A mark only where the session is busy or needs a look.
                        let (mark, _) = ui.allocate_exact_size(vec2(12., 12.), Sense::hover());
                        let tint = |color| if chosen { ink } else { color };
                        match current {
                            State::Working | State::Starting => {
                                Spinner::new().size(10.).color(ink).paint_at(ui, mark)
                            }
                            State::New => {
                                ui.painter().circle_filled(mark.center(), 4., tint(BLUE));
                            }
                            State::Failed => {
                                ui.painter().circle_filled(mark.center(), 4., tint(RED));
                            }
                            _ => {}
                        }
                        ui.vertical(|ui| {
                            ui.add_space(7.);
                            ui.horizontal(|ui| {
                                end(ui, |ui| {
                                    ui.label(small(ago(session.created)).color(dim));
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        let name = bold(&session.title, 12.).color(ink);
                                        ui.add(Label::new(name).truncate().selectable(false));
                                    });
                                });
                            });
                            let facts = format!(
                                "{}  ·  {}  ·  {}",
                                label(&current),
                                agent_name(session),
                                place(session)
                            );
                            ui.add(
                                Label::new(small(facts).color(dim))
                                    .truncate()
                                    .selectable(false),
                            );
                        });
                    });
                    ui.painter()
                        .hline(rect.x_range(), rect.bottom(), Stroke::new(1_f32, LINE));
                    let click =
                        ui.interact(rect, Id::new(("session", &session.id)), Sense::click());
                    if click.clicked() {
                        if !chosen {
                            self.renaming = None;
                        }
                        self.selected = Some(session.id.clone());
                    }
                    if click.double_clicked() {
                        self.renaming = Some(session.title.clone());
                    }
                    // Looking at a session is what marks its output as seen.
                    let activity = panes
                        .iter()
                        .find(|p| p.id == session.id)
                        .map_or(0, |p| p.activity);
                    if chosen && activity > session.seen && current != State::Working {
                        session.seen = activity;
                        asks.send(Ask::Seen(Box::new(session.clone()))).ok();
                    }
                }
            });
    }

    pub fn detail(
        &mut self,
        ui: &mut Ui,
        sessions: &mut Vec<Session>,
        panes: &[Pane],
        repos: &[String],
        asks: &Sender<Ask>,
    ) {
        let Some(at) = sessions
            .iter()
            .position(|s| Some(&s.id) == self.selected.as_ref())
        else {
            return self.blank(ui, sessions, repos, asks);
        };
        let session = &sessions[at];
        let current = state(session, panes);
        let mut rename = None;
        Frame::NONE
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    end(ui, |ui| {
                        if ui
                            .button("Close")
                            .on_hover_text("Stop the agent and end its terminal")
                            .clicked()
                        {
                            self.closing = true;
                        }
                        let finder = ui.button("Show in Finder");
                        if finder.on_hover_text(tilde(&session.cwd)).clicked() {
                            // Off the UI thread: starting a process can stall a frame.
                            let folder = session.cwd.clone();
                            std::thread::spawn(move || {
                                std::process::Command::new("open").arg(folder).status().ok();
                            });
                        }
                        if self.renaming.is_none()
                            && ui
                                .button("Rename")
                                .on_hover_text(
                                    "Give this session a name (or double-click it in the list)",
                                )
                                .clicked()
                        {
                            self.renaming = Some(session.title.clone());
                        }
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            match &mut self.renaming {
                                Some(name) => {
                                    let field = ui.add(
                                        TextEdit::singleline(name)
                                            .font(bold_font(14.))
                                            .desired_width(f32::INFINITY),
                                    );
                                    field.request_focus();
                                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                                        self.renaming = None;
                                    } else if field.lost_focus()
                                        || ui.input(|i| i.key_pressed(Key::Enter))
                                    {
                                        rename = self.renaming.take();
                                    }
                                }
                                None => {
                                    drop(ui.add(Label::new(bold(&session.title, 14.)).truncate()))
                                }
                            }
                            let mut facts = format!(
                                "{}  ·  {}  ·  {}",
                                label(&current),
                                agent_name(session),
                                tilde(&session.cwd)
                            );
                            if let Some(branch) = &session.worktree {
                                facts += &format!("  ·  worktree on {branch}");
                            }
                            facts += &format!("  ·  started {}", ago(session.created));
                            ui.add(Label::new(small(facts).color(MUTED)).truncate());
                        });
                    });
                });
            });
        ui.separator();
        if let Some(name) = rename.filter(|n| !n.trim().is_empty()) {
            let session = &mut sessions[at];
            session.title = name.trim().to_owned();
            asks.send(Ask::Seen(Box::new(session.clone()))).ok();
        }
        if self.closing && self.confirm_close(ui.ctx(), &sessions[at].title) {
            let id = sessions.remove(at).id;
            self.attached.retain(|(s, _)| s != &id);
            self.selected = None;
            asks.send(Ask::DeleteSession(id)).ok();
            return;
        }
        let session = &sessions[at];
        let note = match current {
            State::Failed => session.error.clone(),
            State::Starting => Some("Starting…".into()),
            State::Ended => Some(
                "This terminal is gone, most likely because the computer restarted. Close it and start a new session."
                    .into(),
            ),
            _ => None,
        };
        if let Some(note) = note {
            Frame::NONE
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    let color = if current == State::Failed { RED } else { MUTED };
                    ui.label(RichText::new(note).color(color));
                });
            return;
        }
        let (id, folder) = (session.id.clone(), session.cwd.clone());
        self.terminal(ui, &id, &folder);
    }

    /// Shows a session's terminal, attaching to its tmux session on first view.
    fn terminal(&mut self, ui: &mut Ui, id: &str, folder: &str) {
        // A client that exited was detached; the next frame attaches again.
        self.attached.retain(|(_, t)| !t.exited());
        let at = match self.attached.iter().position(|(s, _)| s == id) {
            Some(at) => at,
            None => {
                // shortcut: starting the tmux client is a process call in a frame, a few milliseconds per attach; move it off the UI thread if it ever shows.
                match Terminal::start(ui.ctx(), folder, Some(crate::tmux::attach(id))) {
                    Ok(terminal) => {
                        if self.attached.len() == ATTACHED {
                            self.attached.remove(0);
                        }
                        self.attached.push((id.to_owned(), terminal));
                        self.attached.len() - 1
                    }
                    Err(error) => {
                        let text = format!("    Could not open the terminal: {error}");
                        ui.label(RichText::new(text).color(RED));
                        return;
                    }
                }
            }
        };
        self.attached[at].1.show(ui);
    }

    /// With no session selected, the pane offers a new one, already filled in.
    fn blank(
        &mut self,
        ui: &mut Ui,
        sessions: &mut Vec<Session>,
        repos: &[String],
        asks: &Sender<Ask>,
    ) {
        let folders = folders(sessions, repos);
        if self.blank.is_none() {
            let mut new = self.fresh();
            // Before any session this run, the folder used most recently.
            if self.last.is_none()
                && let Some(recent) = folders.first()
            {
                new.folder = recent.clone();
            }
            self.blank = Some(new);
        }
        let mut start = false;
        Frame::NONE
            .inner_margin(Margin::symmetric(28, 24))
            .show(ui, |ui| {
                ui.set_max_width(560.);
                ui.label(bold("Start a Session", 16.));
                ui.label(small(
                    "It runs in a terminal that keeps going when you close tm2.",
                ));
                ui.add_space(14.);
                let new = self.blank.as_mut().expect("set above");
                let message = fields(ui, new, &folders);
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    end(ui, |ui| start = start_button(ui, new, message.as_ref()));
                });
            });
        if start && let Some(new) = self.blank.take() {
            self.start(new, sessions, asks);
        }
    }

    fn confirm_close(&mut self, ctx: &Context, title: &str) -> bool {
        let mut close = false;
        let modal = Modal::new("close session".into())
            .frame(Frame::window(&ctx.style()).inner_margin(18))
            .show(ctx, |ui| {
                ui.set_width(380.);
                ui.label(bold("Close this session?", 16.));
                ui.add(Label::new(title).truncate());
                ui.add_space(6.);
                ui.label(small(
                    "The agent is stopped and its terminal ends. Files it changed stay as they are.",
                ));
                ui.add_space(12.);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                    end(ui, |ui| {
                        close = ui.button(RichText::new("Close").color(RED)).clicked()
                            || ui.input(|i| i.key_pressed(Key::Enter));
                    });
                });
            });
        if close || modal.should_close() {
            self.closing = false;
        }
        close
    }

    pub fn dialog(
        &mut self,
        ctx: &Context,
        sessions: &mut Vec<Session>,
        repos: &[String],
        asks: &Sender<Ask>,
    ) {
        if self.new.is_none() {
            return;
        }
        let folders = folders(sessions, repos);
        let mut start = false;
        let new = self.new.as_mut().expect("checked above");
        let modal = Modal::new(Id::new("new session"))
            .frame(Frame::window(&ctx.style()).inner_margin(18))
            .show(ctx, |ui| {
                ui.set_width(460.);
                ui.label(bold("New Session", 14.));
                ui.add_space(6.);
                let message = fields(ui, new, &folders);
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                    end(ui, |ui| start = start_button(ui, new, message.as_ref()));
                });
            });
        let close = modal.should_close();
        if start && let Some(new) = self.new.take() {
            self.start(new, sessions, asks);
        } else if close {
            self.new = None;
        }
    }
}
