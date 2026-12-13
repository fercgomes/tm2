//! An embedded terminal: a shell on a pseudo-terminal, drawn as a grid of cells.
//! The terminal state and escape-code handling are alacritty's; this file starts
//! the shell, draws the cells and passes keys through.

use crate::style::*;
use alacritty_terminal::event::{Event, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode, cell::Flags};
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
    /// Wheel movement not yet a whole line.
    wheel: f32,
}

impl Terminal {
    /// Starts a program in a folder: the given one, or the user's shell.
    pub fn start(
        ctx: &Context,
        folder: &str,
        program: Option<(String, Vec<String>)>,
    ) -> std::io::Result<Self> {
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
            shell: program.map(|(p, args)| tty::Shell::new(p, args)),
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
            wheel: 0.,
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
            // Wheel movement is kept until it adds up to whole lines, so slow scrolls still move.
            self.wheel += ui.input(|i| i.smooth_scroll_delta.y) / cell.y;
            let lines = self.wheel as i32;
            self.wheel -= lines as f32;
            if lines != 0 {
                let mouse = self.term.lock().mode().intersects(TermMode::MOUSE_MODE);
                if mouse {
                    // The program (tmux, an agent's screen) asked for the mouse: send it wheel clicks
                    // at the pointer, in SGR form. 64 is wheel up, 65 wheel down.
                    let at = ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.min) - rect.min;
                    let (col, row) = ((at.x / cell.x) as usize + 1, (at.y / cell.y) as usize + 1);
                    let button = if lines > 0 { 64 } else { 65 };
                    let click = format!("\x1b[<{button};{col};{row}M");
                    self.input
                        .notify(click.repeat(lines.unsigned_abs() as usize).into_bytes());
                } else {
                    self.term.lock().scroll_display(Scroll::Delta(lines));
                }
            }
        }

        let painter = ui.painter_at(rect.expand(6.));
        painter.rect_filled(rect.expand(6.), 0, BG);
        let term = self.term.lock();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        // Cells are drawn as runs of one color, so a full screen is a few hundred shapes, not thousands.
        let mut run = (String::new(), pos2(0., 0.), FG);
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
            let (mut fg, mut bg) = (color(cell_at.cell.fg, FG), color(cell_at.cell.bg, BG));
            if inverse {
                (fg, bg) = (bg, fg);
            }
            if bg != BG {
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
            painter.rect_filled(block, 0, FG.gamma_multiply(0.55));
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

/// Terminals are dark, as agents' screens expect, inside the light app.
const BG: Color32 = Color32::from_rgb(28, 30, 34);
const FG: Color32 = Color32::from_rgb(220, 222, 226);

/// A terminal color on the dark background.
fn color(color: Color, default: Color32) -> Color32 {
    // The sixteen named colors, bright enough to read on the dark background.
    const NAMED: [(u8, u8, u8); 16] = [
        (40, 42, 46),
        (224, 90, 90),
        (120, 200, 110),
        (220, 190, 100),
        (100, 160, 240),
        (200, 130, 220),
        (90, 200, 200),
        (200, 202, 206),
        (100, 104, 110),
        (255, 120, 120),
        (150, 230, 140),
        (240, 215, 130),
        (140, 190, 255),
        (225, 160, 240),
        (130, 225, 225),
        (240, 242, 245),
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
