//! Signals, Ideas, Security and Support: what the scheduled feeds reported into each section.

use crate::data::Ask;
use crate::style::*;
use eframe::egui::*;
use std::sync::mpsc::Sender;
use tm2_core::{Item, now};

#[derive(Default)]
pub struct Feeds {
    selected: Option<String>,
}

pub fn pending(items: &[Item], section: &str) -> usize {
    items
        .iter()
        .filter(|i| i.section == section && i.unread)
        .count()
}

fn age(at: u64) -> String {
    match now().saturating_sub(at) {
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86400),
    }
}

impl Feeds {
    pub fn toolbar(&mut self, ui: &mut Ui, items: &mut [Item], section: &str, asks: &Sender<Ask>) {
        let any = pending(items, section) > 0;
        if ui.add_enabled(any, Button::new("Mark All Read")).clicked() {
            for item in items
                .iter_mut()
                .filter(|i| i.section == section && i.unread)
            {
                item.unread = false;
                asks.send(Ask::Item(Box::new(item.clone()))).ok();
            }
        }
    }

    pub fn status(&self, ui: &mut Ui, items: &[Item], section: &str) {
        let count = items.iter().filter(|i| i.section == section).count();
        ui.label(small(format!(
            "{count} reported, {} unread",
            pending(items, section)
        )));
    }

    pub fn list(&mut self, ui: &mut Ui, items: &mut [Item], section: &str, asks: &Sender<Ask>) {
        ui.spacing_mut().item_spacing.y = 0.;
        // shortcut: filters the items each frame; keep a per-section index if there are thousands.
        let shown: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].section == section)
            .collect();
        if shown.is_empty() {
            ui.add_space(16.);
            let hint = "    Nothing reported yet. Feeds are off until you turn them on in Settings, on the Feeds tab.";
            ui.add(Label::new(small(hint)).wrap());
            return;
        }
        ScrollArea::vertical()
            .auto_shrink(false)
            .show_rows(ui, 44., shown.len(), |ui, range| {
                for at in range {
                    let item = &mut items[shown[at]];
                    let chosen = self.selected.as_ref() == Some(&item.id);
                    let (ink, dim) = if chosen {
                        (Color32::WHITE, Color32::WHITE)
                    } else {
                        (INK, MUTED)
                    };
                    let rect = row(ui, 44., if chosen { BLUE } else { SIDE }, |ui| {
                        ui.vertical(|ui| {
                            ui.add_space(5.);
                            // Unread items are bold; read ones are plain.
                            let title = if item.unread {
                                bold(&item.title, 12.)
                            } else {
                                RichText::new(&item.title)
                            };
                            ui.add(Label::new(title.color(ink)).truncate().selectable(false));
                            let facts = format!("{}  ·  {}", item.feed, age(item.at));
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
                        .interact(rect, Id::new(("item", &item.id)), Sense::click())
                        .clicked()
                    {
                        self.selected = Some(item.id.clone());
                        if item.unread {
                            item.unread = false;
                            asks.send(Ask::Item(Box::new(item.clone()))).ok();
                        }
                    }
                }
            });
    }

    /// Returns the request for a job, when the reader asks to start one from the open item.
    pub fn detail(&mut self, ui: &mut Ui, items: &[Item], section: &str) -> Option<String> {
        let open = items
            .iter()
            .find(|i| Some(&i.id) == self.selected.as_ref() && i.section == section);
        let Some(item) = open else {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() / 2. - 12.);
                ui.label(small("Select an item to read it."));
            });
            return None;
        };
        let mut job = None;
        ScrollArea::vertical()
            .id_salt(("item", &item.id))
            .auto_shrink(false)
            .show(ui, |ui| {
                Frame::NONE
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.;
                        ui.add(Label::new(bold(&item.title, 16.)).wrap());
                        ui.label(small(format!(
                            "{}  ·  reported {} ago",
                            item.feed,
                            age(item.at)
                        )));
                        markdown(ui, &item.summary);
                        ui.add_space(4.);
                        ui.horizontal(|ui| {
                            if !item.url.is_empty()
                                && ui
                                    .button("Open in Browser")
                                    .on_hover_text(&item.url)
                                    .clicked()
                            {
                                ui.ctx().open_url(OpenUrl::new_tab(&item.url));
                            }
                            let start = ui.button("Start Job…");
                            if start
                                .on_hover_text("Open New Job with this item as the request")
                                .clicked()
                            {
                                let source = if item.url.is_empty() {
                                    String::new()
                                } else {
                                    format!("\n\nSource: {}", item.url)
                                };
                                job = Some(format!("{}\n\n{}{source}", item.title, item.summary));
                            }
                        });
                    });
            });
        job
    }
}
