//! The Usage section: what every agent and model run has cost.

use crate::style::*;
use eframe::egui::*;
use tm2_core::Usage;

const COLUMNS: [(&str, f32); 8] = [
    ("Profile", 120.),
    ("Model", 190.),
    ("Runs", 60.),
    ("Failed", 60.),
    ("Input", 100.),
    ("Cached", 100.),
    ("Output", 90.),
    ("Cost", 90.),
];

/// With thousands separators, so token counts can be read at a glance.
fn number(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn cells(ui: &mut Ui, values: [String; 8], heading: bool) {
    for (i, ((_, width), value)) in COLUMNS.iter().zip(values).enumerate() {
        let text = if heading {
            bold(value, 12.)
        } else {
            RichText::new(value)
        };
        let (rect, _) = ui.allocate_exact_size(vec2(*width, ui.available_height()), Sense::hover());
        // Names read from the left, numbers line up on the right.
        let layout = if i < 2 {
            Layout::left_to_right(Align::Center)
        } else {
            Layout::right_to_left(Align::Center)
        };
        ui.new_child(UiBuilder::new().max_rect(rect).layout(layout))
            .add(Label::new(text).truncate());
    }
}

pub fn status(ui: &mut Ui, usage: &[Usage]) {
    let today: f64 = usage.iter().map(|u| u.today).sum();
    let all: f64 = usage.iter().map(|u| u.cost).sum();
    ui.label(small(format!("${today:.2} today")));
    ui.separator();
    ui.label(small(format!("${all:.2} in all")));
    let unpriced: u32 = usage.iter().map(|u| u.unpriced).sum();
    if unpriced > 0 {
        ui.separator();
        let note = format!(
            "{unpriced} runs have no price and are not counted. Add their prices in Settings, on the Agents tab."
        );
        ui.add(Label::new(small(note)).truncate());
    }
}

pub fn table(ui: &mut Ui, usage: &[Usage], by_feature: bool) {
    ui.spacing_mut().item_spacing.y = 0.;
    let mut names = COLUMNS.map(|(name, _)| name.to_owned());
    if by_feature {
        (names[0], names[1]) = ("Feature".into(), "Profile".into());
    }
    bar(ui, 26., |ui| cells(ui, names, true));
    if usage.is_empty() {
        ui.add_space(16.);
        ui.label(small("    No agent or model has run yet."));
        return;
    }
    ScrollArea::vertical()
        .auto_shrink(false)
        .show_rows(ui, 26., usage.len(), |ui, range| {
            for at in range {
                let u = &usage[at];
                let cost = match (u.cost, u.unpriced) {
                    (c, 0) => format!("${c:.2}"),
                    (c, _) if c > 0. => format!("${c:.2} +"),
                    _ => "no price".into(),
                };
                let values = [
                    u.profile.clone(),
                    u.model.clone(),
                    number(u.runs as u64),
                    number(u.failed as u64),
                    number(u.input),
                    number(u.cached),
                    number(u.output),
                    cost,
                ];
                let fill = if at.is_multiple_of(2) { PAPER } else { STRIPE };
                row(ui, 26., fill, |ui| cells(ui, values, false));
            }
        });
}
