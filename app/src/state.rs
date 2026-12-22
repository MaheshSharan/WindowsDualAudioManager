//! The user's choices, what the engine currently sees, and what the window shows.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

pub const MAX_DELAY_MS: u32 = 500;
const CHOICES_FILE: &str = "devices.json";
const NOTICE_FILE: &str = "close-notice-shown";

/// What the user chose for one device. Kept while the device is unplugged.
#[derive(Clone, Serialize, Deserialize)]
pub struct Choice {
    pub name: String,
    pub enabled: bool,
    pub volume: f32,
    pub delay_ms: u32,
}

impl Choice {
    /// Values come from the window or a file on disk, so keep them in range.
    pub fn clamped(mut self) -> Choice {
        self.volume = if self.volume.is_finite() { self.volume.clamp(0.0, 1.0) } else { 1.0 };
        self.delay_ms = self.delay_ms.min(MAX_DELAY_MS);
        self
    }
}

pub type Choices = BTreeMap<String, Choice>;

/// What the engine sees right now.
#[derive(Clone, Default)]
pub struct Live {
    /// Connected devices, id and name.
    pub connected: Vec<(String, String)>,
    pub default_id: String,
    pub source_level: f32,
    /// Peak level of each output that is playing.
    pub playing: HashMap<String, f32>,
}

pub struct Shared {
    folder: PathBuf,
    pub choices: Mutex<Choices>,
    pub live: Mutex<Live>,
    pub unsaved: AtomicBool,
    pub quit: AtomicBool,
    pub engine: Mutex<Option<JoinHandle<()>>>,
}

impl Shared {
    pub fn load(folder: PathBuf) -> Shared {
        let choices = read_choices(&folder.join(CHOICES_FILE));
        Shared {
            folder,
            choices: Mutex::new(choices),
            live: Mutex::default(),
            unsaved: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            engine: Mutex::default(),
        }
    }

    pub fn choices(&self) -> MutexGuard<'_, Choices> {
        self.choices.lock().unwrap()
    }

    /// Writes the choices if they changed. A failed write is retried next time.
    pub fn save(&self) {
        if !self.unsaved.swap(false, Ordering::Relaxed) {
            return;
        }
        let choices = self.choices().clone();
        let result = serde_json::to_vec_pretty(&choices)
            .map_err(std::io::Error::from)
            .and_then(|json| self.write(CHOICES_FILE, &json));
        if let Err(error) = result {
            log::error!("could not save settings: {error}");
            self.unsaved.store(true, Ordering::Relaxed);
        }
    }

    pub fn notice_seen(&self) -> bool {
        self.folder.join(NOTICE_FILE).exists()
    }

    pub fn mark_notice_seen(&self) {
        if let Err(error) = self.write(NOTICE_FILE, b"") {
            log::error!("could not remember the close message: {error}");
        }
    }

    /// Replaces the file in one step, so a crash cannot leave half of it.
    fn write(&self, name: &str, contents: &[u8]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.folder)?;
        let temporary = self.folder.join(format!("{name}.tmp"));
        std::fs::write(&temporary, contents)?;
        std::fs::rename(temporary, self.folder.join(name))
    }
}

fn read_choices(path: &Path) -> Choices {
    let json = match std::fs::read(path) {
        Ok(json) => json,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Choices::new(),
        Err(error) => {
            log::error!("could not read settings: {error}");
            return Choices::new();
        }
    };
    match serde_json::from_slice::<Choices>(&json) {
        Ok(choices) => choices.into_iter().map(|(id, c)| (id, c.clamped())).collect(),
        Err(error) => {
            log::error!("ignoring unreadable settings: {error}");
            Choices::new()
        }
    }
}

#[derive(Serialize)]
pub struct DeviceView {
    id: String,
    name: String,
    connected: bool,
    is_default: bool,
    enabled: bool,
    playing: bool,
    volume: f32,
    delay_ms: u32,
    level: f32,
}

#[derive(Serialize)]
pub struct View {
    source_level: f32,
    devices: Vec<DeviceView>,
}

pub fn view(live: &Live, choices: &Choices) -> View {
    let device = |id: &str, name: &str, connected: bool| {
        let choice = choices.get(id);
        DeviceView {
            id: id.into(),
            name: name.into(),
            connected,
            is_default: id == live.default_id,
            enabled: choice.is_some_and(|c| c.enabled),
            playing: live.playing.contains_key(id),
            volume: choice.map_or(1.0, |c| c.volume),
            delay_ms: choice.map_or(0, |c| c.delay_ms),
            level: live.playing.get(id).copied().unwrap_or(0.0),
        }
    };
    let mut devices: Vec<DeviceView> =
        live.connected.iter().map(|(id, name)| device(id, name, true)).collect();
    // Unplugged devices stay listed while switched on, so it is clear they will resume.
    for (id, choice) in choices {
        if choice.enabled && !live.connected.iter().any(|(c, _)| c == id) {
            devices.push(device(id, &choice.name, false));
        }
    }
    View { source_level: live.source_level, devices }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(enabled: bool, volume: f32, delay_ms: u32) -> Choice {
        Choice { name: "x".into(), enabled, volume, delay_ms }
    }

    #[test]
    fn unplugged_devices_stay_listed_only_while_switched_on() {
        let choices = Choices::from([
            ("on".into(), choice(true, 0.5, 100)),
            ("off".into(), choice(false, 0.5, 100)),
        ]);
        let live = Live {
            connected: vec![("speakers".into(), "Speakers".into())],
            default_id: "speakers".into(),
            ..Live::default()
        };
        let shown = view(&live, &choices).devices;
        let ids: Vec<&str> = shown.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["speakers", "on"]);
        assert!(shown[0].is_default && !shown[1].connected);
    }

    #[test]
    fn values_from_disk_are_kept_in_range() {
        let loaded = choice(true, f32::NAN, u32::MAX).clamped();
        assert_eq!((loaded.volume, loaded.delay_ms), (1.0, MAX_DELAY_MS));
        assert_eq!(choice(true, 7.0, 0).clamped().volume, 1.0);
    }
}
