//! Showing and hiding the window, and the tray icon.

use std::sync::Arc;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, Window, WindowEvent};

use crate::state::Shared;

fn report(action: &str, result: tauri::Result<()>) {
    if let Err(error) = result {
        log::error!("could not {action}: {error}");
    }
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        report("show the window", window.show());
        report("restore the window", window.unminimize());
        report("focus the window", window.set_focus());
    }
}

pub fn hide(window: &Window) {
    report("hide the window", window.hide());
}

/// Closing hides to the tray. The first time, the window says so before it goes;
/// closing again while it says so accepts the message.
pub fn on_event(window: &Window, event: &WindowEvent) {
    let WindowEvent::CloseRequested { api, .. } = event else { return };
    api.prevent_close();
    let shared = window.state::<Arc<Shared>>();
    if shared.notice_seen() {
        hide(window);
    } else if let Err(error) = window.emit("close-notice", ()) {
        log::error!("could not show the close message: {error}");
        hide(window);
    }
}

pub fn add_tray(app: &App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let mut tray = TrayIconBuilder::new()
        .tooltip("Windows Dual Audio Manager")
        .menu(&Menu::with_items(app, &[&open, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}
