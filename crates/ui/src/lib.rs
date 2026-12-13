mod agents;
mod data;
mod feed;
mod inbox;
mod jobs;
mod log;
#[cfg(target_os = "macos")]
mod menu;
mod reviews;
mod settings;
mod style;
mod term;
mod usage;

use eframe::egui::*;
use reviews::Reviews;
use std::time::Instant;
use style::*;

pub struct Section {
    pub name: &'static str,
    /// A one-glyph picture from the built-in symbol font.
    icon: &'static str,
    noun: &'static str,
    /// What its pending count means, for the tooltip.
    pending: &'static str,
}

const fn section(
    name: &'static str,
    icon: &'static str,
    noun: &'static str,
    pending: &'static str,
) -> Section {
    Section {
        name,
        icon,
        noun,
        pending,
    }
}

pub const SECTIONS: [Section; 10] = [
    section("Reviews", "👓", "pull requests", "waiting for your review"),
    section("Agents", "💻", "sessions", "waiting for you"),
    section("Jobs", "🔨", "jobs", "need you"),
    section("Inbox", "📥", "pull requests", "need you"),
    section("Signals", "📡", "signals", "new"),
    section("Ideas", "💡", "ideas", "new"),
    section("Security", "🔒", "findings", "open"),
    section("Support", "💬", "tickets", "waiting"),
    section("Usage", "📊", "runs", "budgets paused"),
    section("Log", "📜", "entries", "new"),
];

/// Position of the Usage section in `SECTIONS`.
const USAGE: usize = 8;
/// Position of the Log section in `SECTIONS`.
const LOG: usize = 9;
/// Position of the Inbox section in `SECTIONS`.
const INBOX: usize = 3;
/// Position of the Jobs section in `SECTIONS`.
const JOBS: usize = 2;
/// Position of the Agents section in `SECTIONS`.
const AGENTS: usize = 1;

const DIGITS: [Key; 10] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
    Key::Num0,
];

/// `started` is when the process began, for the launch-time measurement.
pub fn run(started: Instant) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_app_id("tm2")
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([920.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Things That Matter To Me",
        options,
        Box::new(move |cc| {
            setup(&cc.egui_ctx);
            // TM2_SECTION opens a given section for screenshots, leaving the saved one alone.
            let forced = std::env::var("TM2_SECTION")
                .ok()
                .and_then(|s| s.parse().ok());
            let section: Option<usize> =
                forced.or_else(|| cc.storage.and_then(|s| eframe::get_value(s, "section")));
            let review: Option<Option<String>> =
                cc.storage.and_then(|s| eframe::get_value(s, "review"));
            let mut reviews = Reviews::new(
                &cc.egui_ctx,
                std::env::var("TM2_REVIEW").ok().or(review.flatten()),
            );
            let bench = std::env::var_os("TM2_BENCH").is_some();
            if bench {
                reviews.fill_for_bench();
            }
            Ok(Box::new(App {
                section: section
                    .filter(|&i| i < SECTIONS.len() && !bench)
                    .unwrap_or(0),
                reviews,
                feeds: feed::Feeds::default(),
                settings: settings::Settings::default(),
                picked: None,
                form: std::env::var_os("TM2_FORM").is_some(),
                titled: None,
                by_feature: false,
                jobs: jobs::Jobs::open(std::env::var("TM2_JOB").ok()),
                agents: {
                    let mut agents = agents::Agents::open(std::env::var("TM2_SESSION").ok());
                    agents.terminals.shown = std::env::var("TM2_TERMINAL").is_ok();
                    agents
                },
                started: Some(started),
                bench: bench.then(Vec::new),
                #[cfg(target_os = "macos")]
                menus: menu::install(&cc.egui_ctx).ok(),
                // The screenshot instance stays out of the menu bar.
                #[cfg(target_os = "macos")]
                tray: tray_icon::TrayIconBuilder::new()
                    .with_title("tm2")
                    .with_menu(Box::new(menu::tray()?))
                    .with_tooltip("Things That Matter To Me")
                    .build()
                    .ok()
                    .filter(|_| std::env::var("TM2_SECTION").is_err()),
            }))
        }),
    )
}

struct App {
    section: usize,
    reviews: Reviews,
    agents: agents::Agents,
    jobs: jobs::Jobs,
    feeds: feed::Feeds,
    settings: settings::Settings,
    /// The pull request selected in the Inbox, by address.
    picked: Option<String>,
    /// Open the section's form at start; used for screenshots.
    form: bool,
    /// The pending total the window title last showed.
    titled: Option<usize>,
    #[cfg(target_os = "macos")]
    tray: Option<tray_icon::TrayIcon>,
    /// The Usage table groups by feature instead of by profile and model.
    by_feature: bool,
    /// Taken when the first frame has been painted.
    started: Option<Instant>,
    /// Frame times in seconds, collected only for the benchmark.
    bench: Option<Vec<f32>>,
    #[cfg(target_os = "macos")]
    menus: Option<menu::Menus>,
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if std::env::var_os("TM2_SECTION").is_some() {
            return;
        }
        eframe::set_value(storage, "section", &self.section);
        eframe::set_value(storage, "review", &self.reviews.selected());
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.reviews.poll();
        #[cfg(target_os = "macos")]
        if let Some(i) = self.menus.as_ref().and_then(|m| m.picked.try_iter().last()) {
            match i {
                menu::SETTINGS => self.settings.show_window(),
                menu::SHOW => ctx.send_viewport_cmd(ViewportCommand::Focus),
                i => self.section = i,
            }
        }
        if ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Comma)) {
            self.settings.show_window();
        }
        for (i, key) in DIGITS.into_iter().enumerate() {
            if ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, key)) {
                self.section = i;
            }
        }
        // The window title carries the total, so it shows in the Dock menu, Mission Control and the task bar.
        // shortcut: a title count, not a Dock badge or tray icon; add those with platform code when wanted.
        let r = &self.reviews;
        let total = r.pending()
            + agents::pending(&r.sessions)
            + jobs::pending(&r.jobs)
            + inbox::pending(&r.mine)
            + r.reported.iter().filter(|i| i.unread).count();
        if self.titled != Some(total) {
            self.titled = Some(total);
            let title = if total > 0 {
                format!("Things That Matter To Me ({total})")
            } else {
                "Things That Matter To Me".into()
            };
            ctx.send_viewport_cmd(ViewportCommand::Title(title));
            // The menu bar item carries the same count, visible when the window is not.
            #[cfg(target_os = "macos")]
            if let Some(tray) = &self.tray {
                tray.set_title(Some(if total > 0 {
                    format!("tm2 {total}")
                } else {
                    "tm2".into()
                }));
            }
        }
        if let (true, Ok(tab)) = (self.form, std::env::var("TM2_SETTINGS")) {
            self.settings.show_tab(&tab); // for screenshots of the Settings window
        }
        if self.form {
            let r = &self.reviews;
            match self.section {
                AGENTS => self.agents.compose(),
                JOBS => self.jobs.draft(String::new(), String::new()),
                // The Inbox form needs the pull requests, which arrive a few frames in.
                INBOX => {
                    if let Some(pr) = r.mine.first() {
                        self.picked = Some(pr.url.clone());
                        let picked = inbox::draft(pr, &r.repos);
                        self.jobs.draft(picked.0, picked.1);
                    }
                }
                _ => {}
            }
            self.form = self.section == INBOX && r.mine.is_empty();
        }
        let reviewing = self.section == 0;
        // Signals, Ideas, Security and Support all show what feeds reported into them.
        let fed = (4..=7).contains(&self.section);
        let name = SECTIONS[self.section].name;
        if reviewing {
            self.reviews.keys(ctx);
        }

        if cfg!(not(target_os = "macos")) {
            TopBottomPanel::top("menu").show(ctx, |ui| self.menu_bar(ui));
        }
        // The sections, as a source list: icon, name and what is pending in each.
        SidePanel::left("sections")
            .exact_width(150.)
            .resizable(false)
            .frame(Frame::NONE.fill(Color32::from_rgb(214, 220, 229)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                ui.add_space(8.);
                for (i, s) in SECTIONS.iter().enumerate() {
                    let pending = match i {
                        0 => self.reviews.pending(),
                        AGENTS => agents::pending(&self.reviews.sessions),
                        INBOX => inbox::pending(&self.reviews.mine),
                        JOBS => jobs::pending(&self.reviews.jobs),
                        4..=7 => feed::pending(&self.reviews.reported, s.name),
                        _ => 0,
                    };
                    let chosen = i == self.section;
                    let (rect, click) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::click());
                    let inner = rect.shrink2(vec2(6., 1.));
                    if chosen {
                        ui.painter().rect_filled(inner, 5, BLUE);
                    } else if click.hovered() {
                        ui.painter()
                            .rect_filled(inner, 5, Color32::from_black_alpha(14));
                    }
                    let ink = if chosen { Color32::WHITE } else { INK };
                    let y = rect.center().y;
                    ui.painter().text(
                        pos2(rect.left() + 16., y),
                        Align2::LEFT_CENTER,
                        s.icon,
                        FontId::proportional(13.),
                        ink,
                    );
                    let font = if chosen {
                        bold_font(13.)
                    } else {
                        FontId::proportional(13.)
                    };
                    ui.painter().text(
                        pos2(rect.left() + 40., y),
                        Align2::LEFT_CENTER,
                        s.name,
                        font,
                        ink,
                    );
                    if pending > 0 {
                        let text = if pending > 99 {
                            "99+".to_owned()
                        } else {
                            pending.to_string()
                        };
                        let pill = Rect::from_center_size(
                            pos2(rect.right() - 24., y),
                            vec2(10. + 6. * text.len() as f32, 16.),
                        );
                        // On the selected row the count is white on the blue; elsewhere it is the red of a badge.
                        let (fill, on) = if chosen {
                            (Color32::WHITE, BLUE)
                        } else {
                            (Color32::from_rgb(200, 52, 44), Color32::WHITE)
                        };
                        ui.painter().rect_filled(pill, 8, fill);
                        ui.painter().text(
                            pill.center(),
                            Align2::CENTER_CENTER,
                            text,
                            bold_font(10.),
                            on,
                        );
                    }
                    let key = if cfg!(target_os = "macos") {
                        "⌘"
                    } else {
                        "Ctrl+"
                    };
                    let hint = match pending {
                        0 => format!("{} ({key}{})", s.name, (i + 1) % 10),
                        n => format!("{}: {n} {} ({key}{})", s.name, s.pending, (i + 1) % 10),
                    };
                    if click.on_hover_text(hint).clicked() {
                        self.section = i;
                    }
                }
                // Settings sits apart, at the foot of the list.
                let edge = ui.max_rect();
                let foot = Rect::from_min_size(
                    pos2(edge.left(), edge.bottom() - 34.),
                    vec2(edge.width(), 28.),
                );
                let click = ui.interact(foot, Id::new("settings row"), Sense::click());
                if click.hovered() {
                    ui.painter().rect_filled(
                        foot.shrink2(vec2(6., 1.)),
                        5,
                        Color32::from_black_alpha(14),
                    );
                }
                for (x, text) in [(16., "⚙"), (40., "Settings")] {
                    ui.painter().text(
                        pos2(foot.left() + x, foot.center().y),
                        Align2::LEFT_CENTER,
                        text,
                        FontId::proportional(13.),
                        INK,
                    );
                }
                let key = if cfg!(target_os = "macos") {
                    "⌘,"
                } else {
                    "Ctrl+,"
                };
                if click.on_hover_text(format!("Settings ({key})")).clicked() {
                    self.settings.show_window();
                }
                ui.painter()
                    .vline(edge.right() - 0.5, edge.y_range(), Stroke::new(1_f32, LINE));
            });
        TopBottomPanel::top("toolbar")
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                bar(ui, 42., |ui| {
                    ui.add_space(4.);
                    ui.label(bold(SECTIONS[self.section].name, 14.));
                    if reviewing {
                        ui.separator();
                        self.reviews.toolbar(ui);
                        ui.separator();
                        self.settings.auto_approve(ui, &self.reviews.loader.asks);
                    } else if self.section == USAGE {
                        ui.separator();
                        ui.selectable_value(&mut self.by_feature, false, "By Profile");
                        ui.selectable_value(&mut self.by_feature, true, "By Feature");
                    } else if fed {
                        ui.separator();
                        self.feeds.toolbar(
                            ui,
                            &mut self.reviews.reported,
                            name,
                            &self.reviews.loader.asks,
                        );
                    } else if self.section == INBOX {
                        ui.separator();
                        let r = &self.reviews;
                        if let Some((repo, request)) =
                            inbox::toolbar(ui, &r.mine, &self.picked, &r.repos)
                        {
                            self.jobs.draft(repo, request);
                            self.section = JOBS;
                        }
                    } else if self.section == JOBS {
                        ui.separator();
                        self.jobs
                            .toolbar(ui, &mut self.reviews.jobs, &self.reviews.loader.asks);
                    } else if self.section == AGENTS {
                        ui.separator();
                        self.agents.toolbar(
                            ui,
                            &mut self.reviews.sessions,
                            &self.reviews.loader.asks,
                        );
                    }
                });
            });

        let s = &SECTIONS[self.section];
        TopBottomPanel::bottom("status")
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                bar(ui, 24., |ui| {
                    if reviewing {
                        self.reviews.status(ui);
                    } else if self.section == USAGE {
                        usage::status(ui, &self.reviews.usage);
                    } else if self.section == AGENTS {
                        self.agents.status(ui, &self.reviews.sessions);
                    } else if self.section == LOG {
                        log::status(ui, &self.reviews.audit);
                    } else if self.section == INBOX {
                        inbox::status(ui, &self.reviews.mine, &self.reviews.queue);
                    } else if self.section == JOBS {
                        self.jobs.status(ui, &self.reviews.jobs);
                    } else if fed {
                        self.feeds.status(ui, &self.reviews.reported, name);
                    }
                    // What the daemon is calling out for right now, in every section.
                    if let Some(first) = self.reviews.activity.first() {
                        end(ui, |ui| {
                            ui.add_space(10.);
                            let more = self.reviews.activity.len() - 1;
                            let text = if more > 0 {
                                format!("{first}  (+{more} more)")
                            } else {
                                first.clone()
                            };
                            let shown = ui.add(Label::new(small(text)).truncate());
                            shown.on_hover_text(self.reviews.activity.join("\n"));
                            ui.label(small("●").color(BLUE));
                        });
                    }
                });
            });
        // Usage is one full-width table, so it has no list pane.
        // Reviews keeps its detail pane closed until asked; the list then has the whole window.
        let alone = reviewing && !self.reviews.open;
        if ![USAGE, LOG, INBOX].contains(&self.section) && !alone {
            SidePanel::left("list")
                .default_width(470.)
                .width_range(450.0..=(ctx.content_rect().width() - 620.).max(450.))
                .resizable(true)
                .frame(Frame::NONE.fill(SIDE))
                .show(ctx, |ui| {
                    if fed {
                        self.feeds.list(
                            ui,
                            &mut self.reviews.reported,
                            name,
                            &self.reviews.loader.asks,
                        );
                    } else if self.section == JOBS {
                        self.jobs
                            .list(ui, &mut self.reviews.jobs, &self.reviews.loader.asks);
                    } else if self.section == AGENTS {
                        self.agents
                            .list(ui, &mut self.reviews.sessions, &self.reviews.loader.asks);
                    } else if reviewing {
                        self.reviews.list(ui);
                    } else {
                        bar(ui, 32., |ui| {
                            ui.label(bold(s.name, 12.));
                        });
                    }
                });
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(PAPER))
            .show(ctx, |ui| {
                if alone {
                    ui.painter().rect_filled(ui.max_rect(), 0, SIDE);
                    return self.reviews.list(ui);
                }
                if reviewing {
                    return self.reviews.detail(ui);
                }
                if self.section == USAGE {
                    let rows = if self.by_feature {
                        &self.reviews.usage_features
                    } else {
                        &self.reviews.usage
                    };
                    return usage::table(ui, rows, self.by_feature);
                }
                if fed {
                    if let Some(request) = self.feeds.detail(ui, &self.reviews.reported, name) {
                        self.jobs.draft(String::new(), request);
                        self.section = JOBS;
                    }
                    return;
                }
                if self.section == JOBS {
                    return self.jobs.detail(ui, &self.reviews.jobs);
                }
                if self.section == INBOX {
                    return inbox::table(
                        ui,
                        &self.reviews.mine,
                        &self.reviews.queue,
                        &mut self.picked,
                    );
                }
                if self.section == LOG {
                    return log::table(ui, &self.reviews.audit);
                }
                if self.section == AGENTS {
                    return self.agents.detail(
                        ui,
                        &mut self.reviews.sessions,
                        &self.reviews.loader.asks,
                    );
                }
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() / 2. - 24.);
                    ui.label(bold(format!("No {}", s.noun), 15.));
                    ui.add_space(4.);
                    ui.label(small(format!(
                        "{} isn't connected to anything yet.",
                        s.name
                    )));
                });
            });

        if self.settings.open {
            // Models past runs used, offered wherever a model is named.
            let mut models: Vec<String> =
                self.reviews.usage.iter().map(|u| u.model.clone()).collect();
            models.retain(|m| !m.is_empty());
            models.sort();
            models.dedup();
            self.settings
                .window(ctx, &self.reviews.repos, &models, &self.reviews.loader.asks);
        }
        self.jobs.dialog(
            ctx,
            &mut self.reviews.jobs,
            &self.reviews.repos,
            &self.reviews.loader.asks,
        );
        self.agents.dialog(
            ctx,
            &mut self.reviews.sessions,
            &self.reviews.repos,
            &self.reviews.loader.asks,
        );
        if reviewing {
            self.reviews.dialog(ctx);
        }

        if let Some(started) = self.started.take() {
            eprintln!(
                "first frame built {} ms after launch",
                started.elapsed().as_millis()
            );
        }
        if let Some(times) = &mut self.bench {
            times.extend(frame.info().cpu_usage);
            ctx.request_repaint();
            if ctx.input(|i| i.time) > 5. {
                times.sort_by(f32::total_cmp);
                let ms = |i: usize| times[i.min(times.len() - 1)] * 1000.;
                eprintln!(
                    "bench: {} frames, median {:.2} ms, p99 {:.2} ms, worst {:.2} ms",
                    times.len(),
                    ms(times.len() / 2),
                    ms(times.len() * 99 / 100),
                    ms(times.len() - 1)
                );
                std::process::exit(0);
            }
        }
    }
}

impl App {
    /// In-window menus for platforms without a system menu bar.
    fn menu_bar(&mut self, ui: &mut Ui) {
        MenuBar::new().ui(ui, |ui| {
            ui.menu_button("View", |ui| {
                for (i, s) in SECTIONS.iter().enumerate() {
                    let item = Button::new(s.name).shortcut_text(format!("Ctrl+{}", (i + 1) % 10));
                    if ui.add(item).clicked() {
                        self.section = i;
                    }
                }
            });
        });
    }
}
