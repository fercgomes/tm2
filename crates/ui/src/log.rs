//! The Log section: every decision an agent made and everything tm2 did, newest first.

use crate::style::*;
use eframe::egui::*;
use tm2_core::{Event, now};

const COLUMNS: [(&str, f32); 4] = [
    ("When", 70.),
    ("Who", 80.),
    ("What", 300.),
    ("Subject", 240.),
];

fn ago(at: u64) -> String {
    match now().saturating_sub(at) {
        s if s < 60 => "now".into(),
        s if s < 3600 => format!("{}m ago", s / 60),
        s if s < 86400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86400),
    }
}

fn cells(ui: &mut Ui, values: [RichText; 5]) {
    let widths = COLUMNS.iter().map(|(_, w)| *w).chain([f32::INFINITY]);
    for (width, value) in widths.zip(values) {
        let width = width.min(ui.available_width());
        let (rect, _) = ui.allocate_exact_size(vec2(width, ui.available_height()), Sense::hover());
        let layout = Layout::left_to_right(Align::Center);
        ui.new_child(UiBuilder::new().max_rect(rect).layout(layout))
            .add(Label::new(value).truncate());
    }
}

pub fn status(ui: &mut Ui, log: &[Event]) {
    ui.label(small(format!("{} entries shown, newest first", log.len())));
}

pub fn table(ui: &mut Ui, log: &[Event]) {
    ui.spacing_mut().item_spacing.y = 0.;
    let heading = |name: &str| bold(name, 12.);
    bar(ui, 26., |ui| {
        cells(
            ui,
            [
                heading("When"),
                heading("Who"),
                heading("What"),
                heading("Subject"),
                heading("Detail"),
            ],
        );
    });
    if log.is_empty() {
        ui.add_space(16.);
        ui.label(small("    Nothing has been logged yet."));
        return;
    }
    ScrollArea::vertical()
        .auto_shrink(false)
        .show_rows(ui, 26., log.len(), |ui, range| {
            for at in range {
                let e = &log[at];
                let fill = if at.is_multiple_of(2) { PAPER } else { STRIPE };
                let detail = e
                    .detail
                    .lines()
                    .next()
                    .unwrap_or("")
                    .replace(['*', '`'], "");
                row(ui, 26., fill, |ui| {
                    cells(
                        ui,
                        [
                            small(ago(e.at)),
                            (&e.actor).into(),
                            (&e.what).into(),
                            (&e.subject).into(),
                            small(detail),
                        ],
                    );
                });
            }
        });
}
