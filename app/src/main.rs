//! Desktop app: a window and tray icon over the routing engine.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod logfile;
mod state;
mod window;
mod worker;

use std::sync::Arc;
use std::thread;

use tauri::{App, Manager, RunEvent};

use state::Shared;

fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let folder = app.path().app_config_dir()?;
    logfile::start(&folder)?;
    let shared = Arc::new(Shared::load(folder));
    let for_engine = shared.clone();
    *shared.engine.lock().unwrap() = Some(thread::spawn(move || worker::run(&for_engine)));
    app.manage(shared);
    window::add_tray(app)?;
    if !std::env::args().any(|arg| arg == "--hidden") {
        window::show(app.handle());
    }
    Ok(())
}

fn main() {
    let app = tauri::Builder::default()
        // Must be first: a second launch only brings the running window forward.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| window::show(app)))
        .plugin(tauri_plugin_autostart::Builder::new().arg("--hidden").build())
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::set_device,
            commands::get_autostart,
            commands::set_autostart,
            commands::dismiss_close_notice
        ])
        .setup(setup)
        .on_window_event(window::on_event)
        .build(tauri::generate_context!())
        .expect("could not start the app");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            worker::stop(&app.state::<Arc<Shared>>());
        }
    });
}
