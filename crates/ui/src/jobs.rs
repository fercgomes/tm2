//! The Jobs section: work agents carry out on their own, stage by stage.

use crate::data::Ask;
use crate::style::*;
use eframe::egui::*;
use std::sync::mpsc::Sender;
use tm2_core::{Job, now};

#[derive(Default)]
pub struct Jobs {
    selected: Option<String>,
    /// The New Job form, while it is open.
    new: Option<(String, String)>,
    /// The repository the last job used, offered again in the next New Job form.
    last_repo: String,
    pub terminals: crate::term::Terminals,
}

pub fn pending(jobs: &[Job]) -> usize {
    let needs = |j: &&Job| {
        matches!(j.state.as_str(), "waiting" | "failed") || (j.state == "done" && j.unread)
    };
    jobs.iter().filter(needs).count()
}

fn title(job: &Job) -> &str {
    job.request.lines().next().unwrap_or("")
}

fn state(job: &Job) -> (&'static str, Color32) {
    match job.state.as_str() {
        "running" => ("Running", BLUE),
        "waiting" => ("Waiting for you", AMBER),
        "failed" => ("Failed", AMBER),
        "stopped" => ("Stopped", MUTED),
        _ => ("Done", MUTED),
    }
}

impl Jobs {
    /// Starts with a job open; used for screenshots.
    pub fn open(selected: Option<String>) -> Self {
        Self {
            selected,
            ..Self::default()
        }
    }

    /// Opens the New Job form already filled in. An empty repository means the last one used.
    pub fn draft(&mut self, repo: String, request: String) {
        let repo = if repo.is_empty() {
            self.last_repo.clone()
        } else {
            repo
        };
        self.new = Some((repo, request));
    }

    pub fn toolbar(&mut self, ui: &mut Ui, jobs: &mut Vec<Job>, asks: &Sender<Ask>) {
        if ui.button("New Job…").clicked() {
            self.draft(String::new(), String::new());
        }
        let at = jobs
            .iter()
            .position(|j| Some(&j.id) == self.selected.as_ref());
        let is = |states: &[&str]| at.is_some_and(|at| states.contains(&jobs[at].state.as_str()));
        let mut set = None;
        let go = ui.add_enabled(
            is(&["waiting", "failed", "stopped"]),
            Button::new("Continue"),
        );
        if go.on_hover_text("Run the next stage").clicked() {
            set = Some("running");
        }
        let stop = ui.add_enabled(is(&["running", "waiting"]), Button::new("Stop"));
        if stop
            .on_hover_text("Run no further stages. A stage that is running finishes first.")
            .clicked()
        {
            set = Some("stopped");
        }
        let delete = ui.add_enabled(
            is(&["waiting", "failed", "stopped", "done"]),
            Button::new("Delete"),
        );
        let delete = delete
            .on_hover_text("Remove the job and its worktree. The branch stays, and so does a worktree with uncommitted changes.")
            .clicked();
        if let (Some(state), Some(at)) = (set, at) {
            jobs[at].state = state.into();
            asks.send(Ask::Job(Box::new(jobs[at].clone()))).ok();
        }
        if let (true, Some(at)) = (delete, at) {
            asks.send(Ask::DeleteJob(jobs.remove(at).id)).ok();
            self.selected = None;
        }
        let made = jobs
            .iter()
            .any(|j| Some(&j.id) == self.selected.as_ref() && !j.worktree.is_empty());
        self.terminals.toggle(ui, made);
    }

    pub fn status(&self, ui: &mut Ui, jobs: &[Job]) {
        let noun = if jobs.len() == 1 { "job" } else { "jobs" };
        ui.label(small(format!("{} {noun}", jobs.len())));
        let running = jobs.iter().filter(|j| j.state == "running").count();
        if running > 0 {
            ui.separator();
            ui.label(small(format!("{running} running")));
        }
    }

    pub fn list(&mut self, ui: &mut Ui, jobs: &mut [Job], asks: &Sender<Ask>) {
        ui.spacing_mut().item_spacing.y = 0.;
        if jobs.is_empty() {
            ui.add_space(16.);
            ui.label(small("    No jobs yet. Start one with New Job."));
            return;
        }
        let count = jobs.len();
        ScrollArea::vertical()
            .auto_shrink(false)
            .show_rows(ui, 44., count, |ui, range| {
                for job in &mut jobs[range] {
                    let chosen = self.selected.as_ref() == Some(&job.id);
                    let (word, tone) = state(job);
                    let (ink, dim) = if chosen {
                        (Color32::WHITE, Color32::WHITE)
                    } else {
                        (INK, tone)
                    };
                    let rect = row(ui, 44., if chosen { BLUE } else { SIDE }, |ui| {
                        ui.vertical(|ui| {
                            ui.add_space(5.);
                            ui.add(
                                Label::new(bold(title(job), 12.).color(ink))
                                    .truncate()
                                    .selectable(false),
                            );
                            let stage = job.steps.last().map_or("starting", |s| s.name.as_str());
                            let repo = job.repo.rsplit('/').next().unwrap_or("");
                            let facts = format!("{word}  ·  {stage}  ·  {repo}");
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
                        .interact(rect, Id::new(("job", &job.id)), Sense::click())
                        .clicked()
                    {
                        self.selected = Some(job.id.clone());
                    }
                    // Opening a finished job is what marks it as seen.
                    if chosen && job.unread && job.state != "running" {
                        job.unread = false;
                        asks.send(Ask::Job(Box::new(job.clone()))).ok();
                    }
                }
            });
    }

    pub fn detail(&mut self, ui: &mut Ui, jobs: &[Job]) {
        let Some(job) = jobs.iter().find(|j| Some(&j.id) == self.selected.as_ref()) else {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() / 2. - 12.);
                ui.label(small("Select a job, or start one with New Job."));
            });
            return;
        };
        if self.terminals.shown && !job.worktree.is_empty() {
            return self.terminals.show(ui, &job.worktree);
        }
        ScrollArea::vertical()
            .id_salt(("job", &job.id))
            .auto_shrink(false)
            .show(ui, |ui| {
                Frame::NONE
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.;
                        ui.add(Label::new(bold(title(job), 16.)).wrap());
                        let (word, tone) = state(job);
                        ui.horizontal(|ui| {
                            ui.label(bold(word, 12.).color(tone));
                            ui.label(small(format!(
                                "·  started {}  ·  {}",
                                ago(job.created),
                                tilde(&job.repo)
                            )));
                        });
                        if !job.worktree.is_empty() {
                            ui.label(
                                small(format!("Worktree: {}", tilde(&job.worktree))).monospace(),
                            );
                        }
                        ui.add_space(6.);
                        ui.label(small("Request").color(MUTED));
                        ui.label(&job.request);
                        // shortcut: every stage's output is laid out each frame; draw only visible text if outputs get long.
                        for step in &job.steps {
                            ui.add_space(10.);
                            ui.separator();
                            let outcome = match (&step.output, &step.error) {
                                (_, Some(_)) => "failed",
                                (Some(_), None) => "finished",
                                (None, None) => "running…",
                            };
                            ui.horizontal(|ui| {
                                ui.label(bold(&step.name, 13.));
                                ui.label(small(outcome));
                            });
                            if let Some(error) = &step.error {
                                ui.label(RichText::new(error).color(AMBER));
                            }
                            if step.output.is_none()
                                && step.error.is_none()
                                && !step.partial.is_empty()
                            {
                                ui.label(RichText::new(step.partial.trim_end()).color(MUTED));
                            }
                            if let Some(output) = &step.output {
                                markdown(ui, output);
                            }
                        }
                    });
            });
    }

    pub fn dialog(
        &mut self,
        ctx: &Context,
        jobs: &mut Vec<Job>,
        repos: &[String],
        asks: &Sender<Ask>,
    ) {
        let Some((repo, request)) = &mut self.new else {
            return;
        };
        let mut start = false;
        let modal = Modal::new(Id::new("new job"))
            .frame(Frame::window(&ctx.style()).inner_margin(18))
            .show(ctx, |ui| {
            ui.set_width(480.);
            ui.label(bold("New Job", 14.));
            ui.label(small("Agents work on their own in a new worktree and branch, and may run any command there. They pause for you after the spec and after QA."));
            ui.add_space(6.);
            Grid::new("new job fields").num_columns(2).spacing([10., 8.]).show(ui, |ui| {
                ui.label("Repository");
                folder_picker(ui, "job repository", repo, repos);
                ui.end_row();
                ui.label("Request");
                ui.add(TextEdit::multiline(request).desired_rows(6).desired_width(f32::INFINITY));
                ui.end_row();
            });
            ui.add_space(10.);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
                end(ui, |ui| {
                    let ready = !repo.trim().is_empty() && !request.trim().is_empty();
                    start = ui.add_enabled(ready, Button::new("Start Job")).clicked();
                });
            });
        });
        if start {
            let job = Job {
                // Unique enough for one person, and short enough for a branch name: the time in milliseconds.
                id: format!(
                    "{:x}",
                    std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis())
                ),
                request: request.trim().into(),
                repo: repo.trim().trim_end_matches('/').into(),
                state: "running".into(),
                created: now(),
                ..Job::default()
            };
            self.last_repo = job.repo.clone();
            self.selected = Some(job.id.clone());
            asks.send(Ask::Job(Box::new(job.clone()))).ok();
            jobs.insert(0, job);
        }
        if start || modal.should_close() {
            self.new = None;
        }
    }
}
