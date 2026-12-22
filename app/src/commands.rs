//! What the window may ask for.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_autostart::ManagerExt;

use crate::state::{view, Choice, Shared, View};

#[tauri::command]
pub fn get_state(shared: State<'_, Arc<Shared>>) -> View {
    let live = shared.live.lock().unwrap().clone();
    view(&live, &shared.choices())
}

#[tauri::command]
pub fn set_device(
    shared: State<'_, Arc<Shared>>,
    id: String,
    name: String,
    enabled: bool,
    volume: f32,
    delay_ms: u32,
) {
    let choice = Choice { name, enabled, volume, delay_ms }.clamped();
    shared.choices().insert(id, choice);
    shared.unsaved.store(true, Ordering::Relaxed);
}

#[tauri::command]
pub fn get_autostart(app: AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|error| {
        log::error!("could not read the startup setting: {error}");
        error.to_string()
    })
}

#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    let manager = app.autolaunch();
    let result = if enabled { manager.enable() } else { manager.disable() };
    result.map_err(|error| {
        log::error!("could not change the startup setting: {error}");
        error.to_string()
    })
}

/// The user has read that closing only hides the window.
#[tauri::command]
pub fn dismiss_close_notice(window: WebviewWindow, shared: State<'_, Arc<Shared>>) {
    shared.mark_notice_seen();
    crate::window::hide(&window.as_ref().window());
}
