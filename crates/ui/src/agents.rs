//! The Agents section: conversations with an agent in a folder, outside any workflow.

use crate::data::Ask;
use crate::style::*;
use eframe::egui::*;
use std::sync::mpsc::Sender;
use tm2_core::{Session, Turn, now};

/// Agents whose conversations can be continued.
const AGENTS: [&str; 2] = ["claude", "codex"];

#[derive(Default)]
pub struct Agents {
    selected: Option<String>,
    /// The message being typed to the open session.
    draft: String,
    /// The New Session form, while it is open.
    new: Option<New>,
    /// The agent and folder the last session used, offered again in the next form.
    last: Option<(&'static str, String)>,
    pub terminals: crate::term::Terminals,
}

struct New {
    agent: &'static str,
    folder: String,
    prompt: String,
}

pub fn pending(sessions: &[Session]) -> usize {
    sessions.iter().filter(|s| s.unread).count()
}

fn title(session: &Session) -> &str {
    session
        .turns
        .first()
        .and_then(|t| t.prompt.lines().next())
        .unwrap_or("New session")
}

impl Agents {
    /// Starts with a session open; used for screenshots.
    pub fn open(selected: Option<String>) -> Self {
        Self {
            selected,
            ..Self::default()
        }
    }

    /// Opens the New Session form, on the agent and folder used last.
    pub fn compose(&mut self) {
        let home = || std::env::var("HOME").unwrap_or_default();
        let (agent, folder) = self.last.clone().unwrap_or_else(|| (AGENTS[0], home()));
        self.new = Some(New {
            agent,
            folder,
            prompt: String::new(),
        });
    }

    pub fn toolbar(&mut self, ui: &mut Ui, sessions: &mut Vec<Session>, asks: &Sender<Ask>) {
        if ui.button("New Session…").clicked() {
            self.compose();
        }
        let open = self
            .selected
            .clone()
            .filter(|id| sessions.iter().any(|s| &s.id == id));
        if ui
            .add_enabled(open.is_some(), Button::new("Delete"))
            .clicked()
            && let Some(id) = open
        {
            sessions.retain(|s| s.id != id);
            self.selected = None;
            asks.send(Ask::DeleteSession(id)).ok();
        }
        let open = sessions
            .iter()
            .any(|s| Some(&s.id) == self.selected.as_ref());
        self.terminals.toggle(ui, open);
    }

    pub fn status(&self, ui: &mut Ui, sessions: &[Session]) {
        let working = sessions.iter().filter(|s| s.waiting()).count();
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

    pub fn list(&mut self, ui: &mut Ui, sessions: &mut [Session], asks: &Sender<Ask>) {
        ui.spacing_mut().item_spacing.y = 0.;
        if sessions.is_empty() {
            ui.add_space(16.);
            ui.label(small("    No sessions yet. Start one with New Session."));
            return;
        }
        let count = sessions.len();
        ScrollArea::vertical()
            .auto_shrink(false)
            .show_rows(ui, 44., count, |ui, range| {
                for session in &mut sessions[range] {
                    let chosen = self.selected.as_ref() == Some(&session.id);
                    let fill = if chosen { BLUE } else { SIDE };
                    let (ink, dim) = if chosen {
                        (Color32::WHITE, Color32::WHITE)
                    } else {
                        (INK, MUTED)
                    };
                    let rect = row(ui, 44., fill, |ui| {
                        ui.vertical(|ui| {
                            ui.add_space(5.);
                            let name = bold(title(session), 12.).color(ink);
                            ui.add(Label::new(name).truncate().selectable(false));
                            let state = match session.turns.last() {
                                _ if session.waiting() => "Working",
                                Some(Turn { error: Some(_), .. }) => "Failed",
                                _ if session.unread => "Answered",
                                _ => "Read",
                            };
                            let folder = session.cwd.rsplit('/').next().unwrap_or("");
                            let facts = format!("{state}  ·  {}  ·  {folder}", session.profile);
                            ui.add(
                                Label::new(small(facts).color(dim))
                                    .truncate()
                                    .selectable(false),
                            );
                        });
                    });
                    ui.painter()
                        .hline(rect.x_range(), rect.bottom(), Stroke::new(1_f32, LINE));
                    if ui
                        .interact(rect, Id::new(("session", &session.id)), Sense::click())
                        .clicked()
                    {
                        self.selected = Some(session.id.clone());
                        self.draft.clear();
                    }
                    // Opening a session is what marks its answer as read.
                    if chosen && session.unread && !session.waiting() {
                        session.unread = false;
                        asks.send(Ask::Session(Box::new(session.clone()))).ok();
                    }
                }
            });
    }

    pub fn detail(&mut self, ui: &mut Ui, sessions: &mut [Session], asks: &Sender<Ask>) {
        let Some(session) = sessions
            .iter_mut()
            .find(|s| Some(&s.id) == self.selected.as_ref())
        else {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() / 2. - 12.);
                ui.label(small("Select a session, or start one with New Session."));
            });
            return;
        };
        Frame::NONE
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.add(Label::new(bold(title(session), 16.)).truncate());
                ui.label(small(format!(
                    "{}  ·  {}",
                    session.profile,
                    tilde(&session.cwd)
                )));
            });
        ui.separator();
        if self.terminals.shown {
            return self.terminals.show(ui, &session.cwd);
        }
        // The composer sits at the bottom; the transcript takes what is left above it.
        let mut send = false;
        TopBottomPanel::bottom("composer")
            .frame(Frame::NONE.inner_margin(Margin::symmetric(14, 10)))
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    let busy = session.waiting();
                    let width = ui.available_width() - 70.;
                    let hint = if busy {
                        "The agent is working…"
                    } else {
                        "Message the agent (⌘Return to send)"
                    };
                    let field = TextEdit::multiline(&mut self.draft)
                        .desired_rows(2)
                        .desired_width(width)
                        .hint_text(hint);
                    let typed = ui.add_enabled(!busy, field);
                    let chord = typed.has_focus()
                        && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
                    let ready = !busy && !self.draft.trim().is_empty();
                    send = ui.add_enabled(ready, Button::new("Send")).clicked() || (ready && chord);
                });
            });
        if send {
            let prompt = std::mem::take(&mut self.draft).trim().to_owned();
            session.turns.push(Turn {
                prompt,
                ..Turn::default()
            });
            asks.send(Ask::Session(Box::new(session.clone()))).ok();
        }
        let scroll = ScrollArea::vertical()
            .id_salt(("transcript", &session.id))
            .auto_shrink(false);
        scroll.stick_to_bottom(true).show(ui, |ui| {
            Frame::NONE
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.;
                    // shortcut: every turn is laid out each frame; draw only visible turns if transcripts get long.
                    for turn in &session.turns {
                        ui.label(small("You").color(MUTED));
                        ui.label(&turn.prompt);
                        ui.label(small(&session.profile).color(MUTED));
                        match (&turn.answer, &turn.error) {
                            (Some(answer), _) => markdown(ui, answer),
                            (None, Some(error)) => {
                                drop(ui.label(RichText::new(error).color(AMBER)))
                            }
                            (None, None) => {
                                // What the agent has said and done so far.
                                if !turn.partial.is_empty() {
                                    ui.label(RichText::new(turn.partial.trim_end()).color(MUTED));
                                }
                                ui.label(small("Working…"));
                            }
                        }
                        ui.add_space(8.);
                    }
                });
        });
    }

    pub fn dialog(
        &mut self,
        ctx: &Context,
        sessions: &mut Vec<Session>,
        repos: &[String],
        asks: &Sender<Ask>,
    ) {
        let Some(new) = &mut self.new else {
            return;
        };
        let mut start = false;
        let modal = Modal::new(Id::new("new session"))
            .frame(Frame::window(&ctx.style()).inner_margin(18))
            .show(ctx, |ui| {
                ui.set_width(460.);
                ui.label(bold("New Session", 14.));
                ui.add_space(6.);
                Grid::new("new session fields")
                    .num_columns(2)
                    .spacing([10., 8.])
                    .show(ui, |ui| {
                        ui.label("Agent");
                        ComboBox::from_id_salt("agent")
                            .selected_text(new.agent)
                            .show_ui(ui, |ui| {
                                for agent in AGENTS {
                                    ui.selectable_value(&mut new.agent, agent, agent);
                                }
                            });
                        ui.end_row();
                        ui.label("Folder");
                        folder_picker(ui, "session folder", &mut new.folder, repos);
                        ui.end_row();
                        ui.label("Message");
                        ui.add(
                            TextEdit::multiline(&mut new.prompt)
                                .desired_rows(5)
                                .desired_width(f32::INFINITY),
                        );
                        ui.end_row();
                    });
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                    end(ui, |ui| {
                        // A folder that does not exist shows as the session's error; checking here would touch the disk in a frame.
                        let ready = !new.folder.trim().is_empty() && !new.prompt.trim().is_empty();
                        start = ui.add_enabled(ready, Button::new("Start")).clicked();
                    });
                });
            });
        if start {
            let session = Session {
                // Unique enough for one person: the time, in nanoseconds.
                id: format!(
                    "{:x}",
                    std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos())
                ),
                profile: new.agent.into(),
                cwd: new.folder.trim().into(),
                turns: vec![Turn {
                    prompt: new.prompt.trim().into(),
                    ..Turn::default()
                }],
                created: now(),
                ..Session::default()
            };
            self.selected = Some(session.id.clone());
            self.last = Some((new.agent, session.cwd.clone()));
            asks.send(Ask::Session(Box::new(session.clone()))).ok();
            sessions.insert(0, session);
        }
        if start || modal.should_close() {
            self.new = None;
        }
    }
}
