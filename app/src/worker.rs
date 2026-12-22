//! The thread that owns the audio engine, so the window never waits on audio calls.

use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use audiodual::device::{default_render_id, render_devices, Res};
use audiodual::engine::{Engine, Wanted};

use crate::state::{Live, Shared};

const BUFFER_MS: u32 = 40;
const LEVEL_INTERVAL: Duration = Duration::from_millis(80);
/// Streams and the device list are checked every sixth round, about twice a second.
const ROUNDS_PER_CHECK: u32 = 6;

pub fn run(shared: &Shared) {
    if let Err(error) = wasapi::initialize_mta().ok() {
        log::error!("could not start audio: {error}");
        return;
    }
    let mut engine = Engine::new(Vec::new(), BUFFER_MS);
    let mut live = Live::default();
    let mut round = 0u32;
    while !shared.quit.load(Ordering::Relaxed) {
        engine.set_wanted(wanted(shared));
        if round.is_multiple_of(ROUNDS_PER_CHECK) {
            check_devices(&mut engine, &mut live);
            shared.save();
        }
        round = round.wrapping_add(1);
        live.source_level = engine.source_level();
        live.playing = engine.stats().into_iter().map(|(id, _, s)| (id, s.level)).collect();
        *shared.live.lock().unwrap() = live.clone();
        thread::sleep(LEVEL_INTERVAL);
    }
    engine.stop();
    shared.save();
}

/// Asks the engine thread to finish and waits for it.
pub fn stop(shared: &Shared) {
    shared.quit.store(true, Ordering::Relaxed);
    let engine = shared.engine.lock().unwrap().take();
    if engine.is_some_and(|engine| engine.join().is_err()) {
        log::error!("the audio engine had crashed");
    }
}

fn wanted(shared: &Shared) -> Vec<Wanted> {
    shared
        .choices()
        .iter()
        .filter(|(_, c)| c.enabled)
        .map(|(id, c)| Wanted {
            id: id.clone(),
            name: c.name.clone(),
            delay_ms: c.delay_ms,
            volume: c.volume,
        })
        .collect()
}

fn check_devices(engine: &mut Engine, live: &mut Live) {
    for message in engine.tick() {
        log::info!("{message}");
    }
    // On failure keep the last list; the engine already reports the cause once.
    if let Ok(connected) = connected_devices() {
        live.connected = connected;
    }
    live.default_id = default_render_id().unwrap_or_default();
}

fn connected_devices() -> Res<Vec<(String, String)>> {
    render_devices()?.iter().map(|d| Ok((d.get_id()?, d.get_friendlyname()?))).collect()
}
