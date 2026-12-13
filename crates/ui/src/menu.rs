//! The macOS menu bar. Other platforms draw the same menus inside the window.
use crate::SECTIONS;
use eframe::egui::Context;
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem as Std, Submenu};
use std::sync::mpsc::{Receiver, channel};

const DIGITS: [Code; 10] = [
    Code::Digit1,
    Code::Digit2,
    Code::Digit3,
    Code::Digit4,
    Code::Digit5,
    Code::Digit6,
    Code::Digit7,
    Code::Digit8,
    Code::Digit9,
    Code::Digit0,
];

/// Sent in place of a section number when Settings is picked, here or in the menu bar item.
pub const SETTINGS: usize = usize::MAX;
/// Sent when the menu bar item asks for the main window.
pub const SHOW: usize = usize::MAX - 1;

/// The menu under the menu bar item.
pub fn tray() -> muda::Result<Menu> {
    Menu::with_items(&[
        &MenuItem::with_id("show", "Open Things That Matter To Me", true, None),
        &MenuItem::with_id("settings", "Settings…", true, None),
        &Std::separator(),
        &Std::quit(None),
    ])
}

pub struct Menus {
    _menu: Menu, // the menu bar goes away when this is dropped
    pub picked: Receiver<usize>,
}

pub fn install(ctx: &Context) -> muda::Result<Menus> {
    let app = Submenu::with_items(
        "tm2",
        true,
        &[
            &Std::about(None, None),
            &Std::separator(),
            &MenuItem::with_id(
                "settings",
                "Settings…",
                true,
                Some(Accelerator::new(Modifiers::META, Code::Comma)),
            ),
            &Std::separator(),
            &Std::hide(None),
            &Std::hide_others(None),
            &Std::show_all(None),
            &Std::separator(),
            &Std::quit(None),
        ],
    )?;
    let view = Submenu::new("View", true);
    for (i, s) in SECTIONS.iter().enumerate() {
        let key = Accelerator::new(Modifiers::META, DIGITS[i]);
        view.append(&MenuItem::with_id(i.to_string(), s.name, true, Some(key)))?;
    }
    let window = Submenu::with_items(
        "Window",
        true,
        &[
            &Std::minimize(None),
            &Std::maximize(None),
            &Std::fullscreen(None),
        ],
    )?;
    let menu = Menu::with_items(&[&app, &view, &window])?;
    menu.init_for_nsapp();
    window.set_as_windows_menu_for_nsapp();

    let (tx, picked) = channel();
    let ctx = ctx.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        let picked = match e.id().0.as_str() {
            "settings" => Some(SETTINGS),
            "show" => Some(SHOW),
            id => id.parse().ok(),
        };
        if let Some(i) = picked {
            tx.send(i).ok();
            ctx.request_repaint();
        }
    })));
    Ok(Menus {
        _menu: menu,
        picked,
    })
}
