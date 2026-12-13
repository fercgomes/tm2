use eframe::egui::*;

pub const INK: Color32 = Color32::from_rgb(31, 34, 39);
pub const MUTED: Color32 = Color32::from_rgb(81, 88, 98);
pub const LINE: Color32 = Color32::from_rgb(178, 183, 189);
pub const PAPER: Color32 = Color32::WHITE;
pub const SIDE: Color32 = Color32::from_rgb(231, 236, 243);
pub const STRIPE: Color32 = Color32::from_rgb(241, 245, 250);
pub const AMBER: Color32 = Color32::from_rgb(146, 74, 6);
pub const BLUE: Color32 = Color32::from_rgb(51, 108, 181);

pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    // Leaked once so both faces share one copy of the font file for the life of the app.
    let system = std::fs::read("/System/Library/Fonts/LucidaGrande.ttc")
        .ok()
        .map(|bytes| &*Box::leak(bytes.into_boxed_slice()));
    for (index, name) in ["regular", "bold"].into_iter().enumerate() {
        let mut family = fonts.families[&FontFamily::Proportional].clone();
        if let Some(bytes) = system {
            let mut data = FontData::from_static(bytes);
            data.index = index as u32;
            fonts.font_data.insert(name.into(), data.into());
            family.insert(0, name.into());
        }
        let id = if index == 0 {
            FontFamily::Proportional
        } else {
            FontFamily::Name(name.into())
        };
        fonts.families.insert(id, family);
    }
    ctx.set_fonts(fonts);
    ctx.set_visuals(Visuals::light());
    ctx.style_mut(|s| {
        s.visuals.override_text_color = Some(INK);
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        s.visuals.text_edit_bg_color = Some(PAPER);
        // Scrolled content stops exactly at its pane, so it never draws over the bar above it.
        s.visuals.clip_rect_margin = 0.;
        s.visuals.selection.bg_fill = Color32::from_rgb(181, 215, 255);
        s.visuals.window_corner_radius = 5.into();
        s.spacing.item_spacing = vec2(6.0, 4.0);
        s.spacing.button_padding = vec2(10.0, 3.0);
        s.spacing.interact_size.y = 21.0;
        for t in [TextStyle::Body, TextStyle::Button] {
            s.text_styles.insert(t, FontId::proportional(13.0));
        }
        for v in [
            &mut s.visuals.widgets.inactive,
            &mut s.visuals.widgets.hovered,
            &mut s.visuals.widgets.active,
        ] {
            v.corner_radius = 4.into();
            v.weak_bg_fill = Color32::from_gray(251);
            v.bg_stroke = Stroke::new(1.0_f32, Color32::from_gray(165));
            v.expansion = 0.;
        }
        s.visuals.widgets.hovered.bg_stroke.color = BLUE;
        s.visuals.widgets.active.weak_bg_fill = Color32::from_rgb(203, 221, 244);
    });
}

pub fn bold(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s)
        .family(FontFamily::Name("bold".into()))
        .size(size)
}

pub fn small(s: impl Into<String>) -> RichText {
    RichText::new(s).size(12.0).color(MUTED)
}

/// An on/off switch with its name beside it. Clicking either flips it.
pub fn toggle(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let text = WidgetText::from(name).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Body,
    );
    let size = vec2(34. + 7. + text.size().x, 18.);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, *on, name));
    let track = Rect::from_min_size(rect.min, vec2(34., 18.));
    // The knob slides; where it rests and the track's color both say which way it is.
    let how = ui.ctx().animate_bool_responsive(response.id, *on);
    let fill = Color32::from_gray(176).lerp_to_gamma(BLUE, how);
    ui.painter().rect_filled(track, 9, fill);
    let knob = pos2(
        lerp(track.left() + 9.0..=track.right() - 9., how),
        track.center().y,
    );
    ui.painter().circle_filled(knob, 7., PAPER);
    if response.has_focus() {
        ui.painter()
            .rect_stroke(track.expand(2.), 11, (1., BLUE), StrokeKind::Outside);
    }
    let at = pos2(track.right() + 7., rect.center().y - text.size().y / 2.);
    ui.painter().galley(at, text, INK);
    response
}

pub fn end(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), content);
}

pub fn row(ui: &mut Ui, height: f32, fill: Color32, content: impl FnOnce(&mut Ui)) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect_filled(rect, 0, fill);
    let mut inner = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(10., 0.)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    content(&mut inner);
    rect
}

pub fn bar(ui: &mut Ui, height: f32, content: impl FnOnce(&mut Ui)) {
    let r = Rect::from_min_size(
        ui.next_widget_position(),
        vec2(ui.available_width(), height),
    );
    let mut mesh = Mesh::default();
    for p in [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ] {
        mesh.colored_vertex(
            p,
            Color32::from_gray(if p.y == r.top() { 248 } else { 220 }),
        );
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
    row(ui, height, Color32::TRANSPARENT, content);
    ui.painter()
        .hline(r.x_range(), r.bottom() - 0.5, (1.0, LINE));
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// A path with the home folder written as `~`.
pub fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if path.starts_with(&home) => format!("~{}", &path[home.len()..]),
        _ => path.to_owned(),
    }
}

/// Chooses a folder: one field, with a menu of the repositories found on this machine beside it.
pub fn folder_picker(ui: &mut Ui, id: &str, folder: &mut String, repos: &[String]) {
    ui.horizontal(|ui| {
        let width = ui.available_width() - 34.;
        ui.add(
            TextEdit::singleline(folder)
                .id_salt(id)
                .desired_width(width)
                .hint_text("Choose a repository, or type any folder"),
        );
        let menu = ui.menu_button("▾", |ui| {
            ScrollArea::vertical().max_height(320.).show(ui, |ui| {
                for repo in repos {
                    if ui.selectable_label(folder == repo, tilde(repo)).clicked() {
                        *folder = repo.clone();
                        ui.close();
                    }
                }
            });
        });
        menu.response.on_hover_text("Repositories on this machine");
    });
}

/// How long ago a time was, in the largest fitting unit.
pub fn ago(at: u64) -> String {
    match tm2_core::now().saturating_sub(at) {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{}m ago", s / 60),
        s if s < 86400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86400),
    }
}

/// Shows agent-written markdown: headings, lists, quotes, rules, tables, code blocks, and inline
/// **bold**, `code` and [links](url). Anything else is plain text.
// shortcut: parses and lays the text out again each frame; cache the layout if long documents get slow.
pub fn markdown(ui: &mut Ui, text: &str) {
    ui.spacing_mut().item_spacing.y = 4.;
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        // A fenced code block runs to its closing fence; its language tag is dropped.
        if trimmed.starts_with("```") {
            let start = i + 1;
            i = start;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                i += 1;
            }
            code_block(ui, &lines[start..i.min(lines.len())]);
            i += 1;
            continue;
        }
        // A table is a run of lines that start with a pipe.
        if trimmed.starts_with('|') {
            let start = i;
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                i += 1;
            }
            table(ui, &lines[start..i]);
            continue;
        }
        i += 1;
        if trimmed.is_empty() {
            ui.add_space(4.);
            continue;
        }
        if ["---", "***", "___"].contains(&trimmed.trim_end()) {
            ui.separator();
            continue;
        }
        let heading = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&heading) && trimmed[heading..].starts_with(' ') {
            let size = [17., 15., 14., 13., 13., 13.][heading - 1];
            ui.add_space(6.);
            ui.label(inline(trimmed[heading..].trim(), bold_font(size), INK));
            continue;
        }
        if let Some(quote) = trimmed.strip_prefix('>') {
            Frame::NONE
                .inner_margin(Margin {
                    left: 10,
                    ..Margin::ZERO
                })
                .show(ui, |ui| {
                    let r = ui.max_rect();
                    ui.label(inline(quote.trim(), FontId::proportional(13.), MUTED));
                    let bar = Rect::from_min_max(
                        r.left_top(),
                        pos2(r.left() + 3., ui.min_rect().bottom()),
                    );
                    ui.painter().rect_filled(bar, 1, LINE);
                });
            continue;
        }
        // List items keep their nesting from the indent; numbered items keep their number.
        let indent = (line.len() - trimmed.len()) as f32 / 2. * 14.;
        let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
        let (marker, body) = if let Some(rest) = ["- ", "* ", "+ "]
            .iter()
            .find_map(|m| trimmed.strip_prefix(m))
        {
            ("•".to_owned(), rest)
        } else if digits > 0 && trimmed[digits..].starts_with(". ") {
            (trimmed[..digits + 1].to_owned(), &trimmed[digits + 2..])
        } else {
            ui.label(inline(trimmed, FontId::proportional(13.), INK));
            continue;
        };
        ui.horizontal_top(|ui| {
            ui.add_space(indent);
            let (lead, _) = ui.allocate_exact_size(vec2(18., 16.), Sense::hover());
            ui.painter().text(
                lead.right_top() + vec2(-4., 1.),
                Align2::RIGHT_TOP,
                marker,
                FontId::proportional(13.),
                MUTED,
            );
            // Labels in a row do not wrap unless told to; the item takes what is left of the width.
            ui.add(Label::new(inline(body, FontId::proportional(13.), INK)).wrap());
        });
    }
}

/// One line of markdown with its **bold**, `code` and [link](url) spans; a link shows its text only.
fn inline(line: &str, font: FontId, color: Color32) -> text::LayoutJob {
    let plain = TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    };
    let mut job = text::LayoutJob::default();
    let (mut strong, mut rest) = (false, line);
    while !rest.is_empty() {
        let next = rest.find(['`', '*', '[']).unwrap_or(rest.len());
        let format = if strong {
            TextFormat {
                font_id: bold_font(font.size),
                ..plain.clone()
            }
        } else {
            plain.clone()
        };
        job.append(&rest[..next], 0., format.clone());
        rest = &rest[next..];
        if let Some(after) = rest.strip_prefix("**") {
            strong = !strong;
            rest = after;
        } else if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            let code = TextFormat {
                font_id: FontId::monospace(font.size - 1.),
                background: STRIPE,
                ..plain.clone()
            };
            job.append(&after[..end], 0., code);
            rest = &after[end + 1..];
        } else if let Some(after) = rest.strip_prefix('[')
            && let Some(close) = after.find("](")
            && let Some(end) = after[close..].find(')')
        {
            let link = TextFormat {
                color: BLUE,
                ..format
            };
            job.append(&after[..close], 0., link);
            rest = &after[close + end + 1..];
        } else if let Some(c) = rest.chars().next() {
            job.append(&rest[..c.len_utf8()], 0., format);
            rest = &rest[c.len_utf8()..];
        }
    }
    job
}

fn code_block(ui: &mut Ui, lines: &[&str]) {
    Frame::NONE
        .fill(STRIPE)
        .stroke(Stroke::new(1_f32, Color32::from_rgb(222, 228, 236)))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::horizontal()
                .id_salt(ui.next_auto_id())
                .show(ui, |ui| {
                    let code = RichText::new(lines.join("\n")).font(FontId::monospace(12.));
                    ui.add(Label::new(code).extend());
                });
        });
}

/// A markdown table: the first row is the header and the dashes row under it is dropped.
fn table(ui: &mut Ui, lines: &[&str]) {
    let rows: Vec<Vec<&str>> = lines
        .iter()
        .map(|l| {
            let l = l.trim().trim_start_matches('|').trim_end_matches('|');
            l.split('|').map(str::trim).collect()
        })
        .filter(|cells: &Vec<&str>| {
            !cells
                .iter()
                .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
        })
        .collect();
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    ui.add_space(2.);
    Frame::NONE
        .stroke(Stroke::new(1_f32, Color32::from_rgb(222, 228, 236)))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            Grid::new(ui.next_auto_id())
                .striped(true)
                .spacing([16., 6.])
                .max_col_width((ui.available_width() / columns as f32).max(80.))
                .show(ui, |ui| {
                    for (r, row) in rows.iter().enumerate() {
                        for cell in row {
                            let font = if r == 0 {
                                bold_font(12.)
                            } else {
                                FontId::proportional(12.)
                            };
                            ui.add(Label::new(inline(cell, font, INK)).wrap());
                        }
                        ui.end_row();
                    }
                });
        });
    ui.add_space(2.);
}
