//! An embedded terminal: a shell on a pseudo-terminal, drawn as a grid of cells.
//! The terminal state and escape-code handling are alacritty's; this file starts
//! the shell, draws the cells and passes keys through.

use crate::style::*;
use alacritty_terminal::event::{Event, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, cell::Flags};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use eframe::egui::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Lines kept above the screen; the limit on what one terminal holds in memory.
const HISTORY: usize = 2000;

/// Receives the terminal's own events on its reader thread.
#[derive(Clone)]
struct Proxy {
    ctx: Context,
    exited: Arc<AtomicBool>,
    /// Answers the terminal owes the program, such as its cursor position.
    replies: Arc<Mutex<Vec<String>>>,
}

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => drop(self.replies.lock().map(|mut r| r.push(text))),
            Event::Exit | Event::ChildExit(_) => self.exited.store(true, Ordering::Relaxed),
            _ => {}
        }
        // Paint only when the terminal says something changed.
        self.ctx.request_repaint();
    }
}

pub struct Terminal {
    term: Arc<FairMutex<Term<Proxy>>>,
    input: Notifier,
    proxy: Proxy,
    size: (usize, usize),
}

impl Terminal {
    /// Starts the user's shell in a folder.
    pub fn start(ctx: &Context, folder: &str) -> std::io::Result<Self> {
        let proxy = Proxy {
            ctx: ctx.clone(),
            exited: Arc::default(),
            replies: Arc::default(),
        };
        let (cols, lines) = (80, 24);
        let window = WindowSize {
            num_lines: lines as u16,
            num_cols: cols as u16,
            cell_width: 8,
            cell_height: 16,
        };
        let mut options = tty::Options {
            working_directory: Some(folder.into()),
            ..Default::default()
        };
        options.env.insert("TERM".into(), "xterm-256color".into());
        let pty = tty::new(&options, window, 0)?;
        let config = Config {
            scrolling_history: HISTORY,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(
            config,
            &TermSize::new(cols, lines),
            proxy.clone(),
        )));
        let events = EventLoop::new(term.clone(), proxy.clone(), pty, false, false)?;
        let input = Notifier(events.channel());
        events.spawn();
        Ok(Self {
            term,
            input,
            proxy,
            size: (cols, lines),
        })
    }

    pub fn exited(&self) -> bool {
        self.proxy.exited.load(Ordering::Relaxed)
    }

    /// Draws the terminal in all the space left and sends it the keys typed while it has focus.
    pub fn show(&mut self, ui: &mut Ui) {
        let font = FontId::monospace(12.);
        let cell = ui.fonts_mut(|f| vec2(f.glyph_width(&font, 'm'), f.row_height(&font)));
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        let rect = rect.shrink(6.);
        let size = (
            ((rect.width() / cell.x) as usize).max(20),
            ((rect.height() / cell.y) as usize).max(4),
        );
        if size != self.size {
            self.size = size;
            self.term.lock().resize(TermSize::new(size.0, size.1));
            let (w, h) = (cell.x as u16, cell.y as u16);
            self.input.on_resize(WindowSize {
                num_lines: size.1 as u16,
                num_cols: size.0 as u16,
                cell_width: w,
                cell_height: h,
            });
        }
        if response.clicked() {
            response.request_focus();
        }
        let focused = response.has_focus();
        if focused {
            // Tab, arrows and Escape belong to the shell, not to moving between controls.
            let keep = EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(response.id, keep));
            self.keys(ui);
        }
        if let Ok(mut replies) = self.proxy.replies.lock() {
            for reply in replies.drain(..) {
                self.input.notify(reply.into_bytes());
            }
        }
        if response.hovered() {
            let lines = ui.input(|i| i.smooth_scroll_delta.y / cell.y) as i32;
            if lines != 0 {
                self.term.lock().scroll_display(Scroll::Delta(lines));
            }
        }

        let painter = ui.painter_at(rect.expand(6.));
        painter.rect_filled(rect.expand(6.), 0, PAPER);
        let term = self.term.lock();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        // Cells are drawn as runs of one color, so a full screen is a few hundred shapes, not thousands.
        let mut run = (String::new(), pos2(0., 0.), INK);
        let flush = |run: &mut (String, Pos2, Color32)| {
            if !run.0.trim_end().is_empty() {
                painter.text(run.1, Align2::LEFT_TOP, &run.0, font.clone(), run.2);
            }
            run.0.clear();
        };
        let mut last = (i32::MIN, 0);
        for cell_at in content.display_iter {
            let (line, column) = (cell_at.point.line.0 + offset, cell_at.point.column.0);
            let at = rect.min + vec2(column as f32 * cell.x, line as f32 * cell.y);
            let inverse = cell_at.cell.flags.contains(Flags::INVERSE);
            let (mut fg, mut bg) = (color(cell_at.cell.fg, INK), color(cell_at.cell.bg, PAPER));
            if inverse {
                (fg, bg) = (bg, fg);
            }
            if bg != PAPER {
                painter.rect_filled(Rect::from_min_size(at, cell), 0, bg);
            }
            if (line, column) != (last.0, last.1 + 1) || fg != run.2 {
                flush(&mut run);
                run.1 = at;
                run.2 = fg;
            }
            run.0
                .push(if cell_at.cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    '\u{200b}'
                } else {
                    cell_at.cell.c
                });
            last = (line, column);
        }
        flush(&mut run);
        let cursor = content.cursor.point;
        let at = rect.min
            + vec2(
                cursor.column.0 as f32 * cell.x,
                (cursor.line.0 + offset) as f32 * cell.y,
            );
        let block = Rect::from_min_size(at, cell);
        if focused {
            painter.rect_filled(block, 0, INK.gamma_multiply(0.45));
        } else {
            painter.rect_stroke(block, 0, Stroke::new(1_f32, MUTED), StrokeKind::Inside);
        }
        let _ = term.columns(); // keeps Dimensions in use for the size the grid was drawn at
    }

    /// Turns this frame's key events into the bytes a terminal program expects.
    fn keys(&mut self, ui: &Ui) {
        let mut out = Vec::new();
        ui.input(|input| {
            for event in &input.events {
                match event {
                    eframe::egui::Event::Text(text) | eframe::egui::Event::Paste(text) => {
                        out.extend_from_slice(text.as_bytes())
                    }
                    eframe::egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => {
                        let name = key.name();
                        let bytes: &[u8] = match key {
                            // Control with a letter is that letter's control code.
                            _ if modifiers.ctrl
                                && name.len() == 1
                                && name.as_bytes()[0].is_ascii_alphabetic() =>
                            {
                                out.push(name.as_bytes()[0] & 0x1f);
                                continue;
                            }
                            Key::Enter => b"\r",
                            Key::Backspace => b"\x7f",
                            Key::Tab => b"\t",
                            Key::Escape => b"\x1b",
                            Key::ArrowUp => b"\x1b[A",
                            Key::ArrowDown => b"\x1b[B",
                            Key::ArrowRight => b"\x1b[C",
                            Key::ArrowLeft => b"\x1b[D",
                            Key::Home => b"\x1b[H",
                            Key::End => b"\x1b[F",
                            Key::Delete => b"\x1b[3~",
                            Key::PageUp => b"\x1b[5~",
                            Key::PageDown => b"\x1b[6~",
                            _ => b"",
                        };
                        out.extend_from_slice(bytes);
                    }
                    _ => {}
                }
            }
        });
        if !out.is_empty() {
            self.term.lock().scroll_display(Scroll::Bottom);
            self.input.notify(out);
        }
    }
}

/// A terminal color on the app's light background.
fn color(color: Color, default: Color32) -> Color32 {
    // The sixteen named colors, darkened enough to read on white.
    const NAMED: [(u8, u8, u8); 16] = [
        (40, 40, 40),
        (190, 30, 40),
        (20, 130, 50),
        (150, 110, 0),
        (30, 90, 200),
        (150, 50, 170),
        (10, 130, 140),
        (120, 120, 120),
        (90, 90, 90),
        (220, 50, 60),
        (30, 160, 70),
        (180, 140, 10),
        (60, 120, 230),
        (180, 80, 200),
        (20, 160, 170),
        (60, 60, 60),
    ];
    let named = |i: usize| {
        NAMED
            .get(i)
            .map_or(default, |(r, g, b)| Color32::from_rgb(*r, *g, *b))
    };
    match color {
        Color::Spec(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
        Color::Named(NamedColor::Foreground | NamedColor::Background) => default,
        Color::Named(name) => named(name as usize),
        Color::Indexed(i) if i < 16 => named(i as usize),
        // The 6x6x6 color cube, then the gray ramp.
        Color::Indexed(i) if i < 232 => {
            let level = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
            let i = i - 16;
            Color32::from_rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        Color::Indexed(i) => Color32::from_gray(8 + (i - 232) * 10),
    }
}

/// The terminals that are open, by the folder each runs in.
#[derive(Default)]
pub struct Terminals {
    open: Vec<(String, Terminal)>,
    /// The folder is shown as a terminal in place of the usual detail pane.
    pub shown: bool,
}

impl Terminals {
    /// A toolbar button that switches the detail pane to a terminal and back.
    pub fn toggle(&mut self, ui: &mut Ui, enabled: bool) {
        let button = ui.add_enabled(enabled, Button::new("Terminal").selected(self.shown));
        if button
            .on_hover_text("A shell in this folder, in place of the pane on the right")
            .clicked()
        {
            self.shown = !self.shown;
        }
    }

    /// Draws the terminal for a folder, starting its shell on first use.
    pub fn show(&mut self, ui: &mut Ui, folder: &str) {
        self.open.retain(|(_, terminal)| !terminal.exited());
        let at = match self.open.iter().position(|(f, _)| f == folder) {
            Some(at) => at,
            None => {
                // shortcut: starting the shell is a process call in a frame, a few milliseconds once per folder; move it to the loader thread if it ever shows.
                match Terminal::start(ui.ctx(), folder) {
                    Ok(terminal) => {
                        // Each terminal holds a shell and its history, so only a few stay open.
                        if self.open.len() == 4 {
                            self.open.remove(0);
                        }
                        self.open.push((folder.to_owned(), terminal));
                        self.open.len() - 1
                    }
                    Err(error) => {
                        ui.label(
                            RichText::new(format!(
                                "    Could not start a shell in {folder}: {error}"
                            ))
                            .color(AMBER),
                        );
                        return;
                    }
                }
            }
        };
        self.open[at].1.show(ui);
    }
}
