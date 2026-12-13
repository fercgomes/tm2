//! The Inbox section: your own open pull requests and what each one is waiting on.

use crate::style::*;
use eframe::egui::*;
use tm2_core::{Pr, Queue, now};

const COLUMNS: [(&str, f32); 5] = [
    ("Needs", 150.),
    ("Repository", 210.),
    ("CI", 80.),
    ("Reviews", 150.),
    ("Age", 60.),
];

/// Why a pull request of yours needs you now, if it does.
pub fn needs(pr: &Pr) -> Option<&'static str> {
    let changes = pr.decision.as_deref() == Some("CHANGES_REQUESTED");
    match pr.checks.as_deref() {
        Some("FAILURE" | "ERROR") => Some("Fix CI"),
        _ if changes => Some("Address changes"),
        _ if pr.open > 0 => Some("Answer threads"),
        Some("SUCCESS") if pr.decision.as_deref() == Some("APPROVED") && !pr.draft => {
            Some("Ready to merge")
        }
        _ => None,
    }
}

pub fn pending(mine: &[Pr]) -> usize {
    mine.iter().filter(|pr| needs(pr).is_some()).count()
}

fn cells(ui: &mut Ui, values: [RichText; 6]) {
    let widths = COLUMNS.iter().map(|(_, w)| *w).chain([f32::INFINITY]);
    for (width, value) in widths.zip(values) {
        let width = width.min(ui.available_width());
        let (rect, _) = ui.allocate_exact_size(vec2(width, ui.available_height()), Sense::hover());
        let layout = Layout::left_to_right(Align::Center);
        let label = Label::new(value).truncate().selectable(false);
        ui.new_child(UiBuilder::new().max_rect(rect).layout(layout))
            .add(label);
    }
}

pub fn status(ui: &mut Ui, mine: &[Pr], queue: &Queue) {
    match &queue.error {
        Some(error) => {
            ui.label(small(format!("Merge queue unavailable: {error}")));
            ui.separator();
        }
        None if !queue.items.is_empty() => {
            ui.label(small(format!("{} in the merge queue", queue.items.len())));
            ui.separator();
        }
        None => {}
    }
    ui.label(small(format!(
        "{} open, {} need you",
        mine.len(),
        pending(mine)
    )));
    ui.separator();
    ui.label(small("Double-click a row to open it on GitHub"));
}

/// The row's tint when it is the selected one.
const PICKED: Color32 = Color32::from_rgb(200, 220, 247);

/// What a job on this pull request would be asked to do, from what it is waiting on.
fn request(pr: &Pr) -> String {
    let task = match needs(pr) {
        Some("Fix CI") => "Fix the failing CI checks on",
        Some("Address changes") => "Address the changes reviewers requested on",
        Some("Answer threads") => "Resolve the open review threads on",
        _ => "Continue the work on",
    };
    format!(
        "{task} pull request #{} ({}).\n\nStart from its branch, {}, not from the default branch.\n{}",
        pr.number, pr.title, pr.head, pr.url
    )
}

/// Returns the repository and request for a job, when one is asked for on the selected pull request.
pub fn toolbar(
    ui: &mut Ui,
    mine: &[Pr],
    picked: &Option<String>,
    repos: &[String],
) -> Option<(String, String)> {
    let pr = mine.iter().find(|pr| Some(&pr.url) == picked.as_ref());
    if ui
        .add_enabled(pr.is_some(), Button::new("Open on GitHub"))
        .clicked()
        && let Some(pr) = pr
    {
        ui.ctx().open_url(OpenUrl::new_tab(&pr.url));
    }
    let start = ui.add_enabled(pr.is_some(), Button::new("Start Job…"));
    let start = start
        .on_hover_text("Open New Job with this pull request's checkout and what it needs filled in")
        .clicked();
    pr.filter(|_| start).map(|pr| draft(pr, repos))
}

/// The repository and request for a job on a pull request.
pub fn draft(pr: &Pr, repos: &[String]) -> (String, String) {
    // The local checkout is the discovered repository with the same name; none found leaves the choice open.
    let name = pr.repo.rsplit('/').next();
    let local = repos.iter().find(|r| r.rsplit('/').next() == name);
    (local.cloned().unwrap_or_default(), request(pr))
}

pub fn table(ui: &mut Ui, mine: &[Pr], queue: &Queue, picked: &mut Option<String>) {
    ui.spacing_mut().item_spacing.y = 0.;
    let h = |name: &str| bold(name, 12.);
    bar(ui, 26., |ui| {
        cells(
            ui,
            [
                h("Needs"),
                h("Repository"),
                h("CI"),
                h("Reviews"),
                h("Age"),
                h("Pull request"),
            ],
        )
    });
    if mine.is_empty() {
        ui.add_space(16.);
        ui.label(small("    You have no open pull requests."));
        return;
    }
    ScrollArea::vertical()
        .auto_shrink(false)
        .show_rows(ui, 26., mine.len(), |ui, range| {
            for at in range {
                let pr = &mine[at];
                let fill = match at.is_multiple_of(2) {
                    _ if picked.as_ref() == Some(&pr.url) => PICKED,
                    true => PAPER,
                    false => STRIPE,
                };
                let queued = queue
                    .items
                    .iter()
                    .find(|q| q.number == pr.number && pr.repo.ends_with("/posthog"));
                let need = match needs(pr) {
                    // Its place in the merge queue says more than anything else about it.
                    _ if queued.is_some_and(|q| q.state != "Merged" && q.state != "Cancelled") => {
                        bold(
                            format!("Queue: {}", queued.map_or("", |q| q.state.as_str())),
                            12.,
                        )
                        .color(BLUE)
                    }
                    Some(need) => bold(need, 12.).color(AMBER),
                    None if pr.draft => small("Draft"),
                    None => small("Waiting on others"),
                };
                let ci = match pr.checks.as_deref() {
                    Some("SUCCESS") => "Passed",
                    Some("FAILURE" | "ERROR") => "Failed",
                    Some(_) => "Running",
                    None => "",
                };
                let reviews = match pr.decision.as_deref() {
                    Some("APPROVED") => "Approved",
                    Some("CHANGES_REQUESTED") => "Changes requested",
                    _ => "Not reviewed",
                };
                let days = now().saturating_sub(pr.waiting) / 86400;
                let rect = row(ui, 26., fill, |ui| {
                    let place = format!("{} #{}", pr.repo, pr.number);
                    cells(
                        ui,
                        [
                            need,
                            place.into(),
                            ci.into(),
                            reviews.into(),
                            format!("{days}d").into(),
                            (&pr.title).into(),
                        ],
                    );
                });
                let click = ui.interact(rect, Id::new(("mine", &pr.url)), Sense::click());
                if click.clicked() {
                    *picked = Some(pr.url.clone());
                }
                if click.double_clicked() {
                    ui.ctx().open_url(OpenUrl::new_tab(&pr.url));
                }
            }
        });
}
