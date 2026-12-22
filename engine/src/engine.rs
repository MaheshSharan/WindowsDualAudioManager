//! Keeps every wanted output playing what the default output plays, through
//! default-device changes, unplugging and reconnecting. Call `tick` regularly.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use wasapi::DeviceEnumerator;

use crate::channel::{Channel, Stats};
use crate::device::{default_render_id, render_devices, Res};
use crate::stream::{capture, render, Format, Sinks, Worker};

/// Ticks a stream must survive before an earlier failure is worth reporting again.
const STABLE_TICKS: u32 = 10;

/// A device the user wants to hear audio on.
#[derive(Clone)]
pub struct Wanted {
    pub id: String,
    pub name: String,
    pub delay_ms: u32,
    pub volume: f32,
}

struct Output {
    worker: Worker,
    channel: Arc<Mutex<Channel>>,
    ticks: u32,
}

/// One capture source and the outputs copying it.
struct Session {
    source_id: String,
    format: Format,
    capture: Worker,
    sinks: Sinks,
    outputs: HashMap<String, Output>,
    /// Peak of the captured audio, as f32 bits.
    level: Arc<AtomicU32>,
    ticks: u32,
}

impl Session {
    fn start(source_id: String) -> Res<Session> {
        let format = Format::of_device(&source_id)?;
        let sinks = Sinks::default();
        let level = Arc::new(AtomicU32::new(0));
        let capture = {
            let (id, sinks, level) = (source_id.clone(), sinks.clone(), level.clone());
            Worker::spawn(move |stop| capture(&id, format, &sinks, &level, stop))
        };
        let outputs = HashMap::new();
        Ok(Session { source_id, format, capture, sinks, outputs, level, ticks: 0 })
    }

    fn add(&mut self, wanted: &Wanted, buffer_ms: u32) {
        let format = self.format;
        let channels = usize::from(format.channels);
        let mut channel = Channel::new(format.rate, channels, buffer_ms, wanted.delay_ms);
        channel.set(wanted.volume, wanted.delay_ms);
        let channel = Arc::new(Mutex::new(channel));
        self.sinks.lock().unwrap().insert(wanted.id.clone(), channel.clone());
        let worker = {
            let (id, channel) = (wanted.id.clone(), channel.clone());
            Worker::spawn(move |stop| render(&id, format, &channel, stop))
        };
        self.outputs.insert(wanted.id.clone(), Output { worker, channel, ticks: 0 });
    }

    fn remove(&mut self, id: &str) -> Option<String> {
        self.sinks.lock().unwrap().remove(id);
        self.outputs.remove(id).and_then(|output| output.worker.stop())
    }

    fn close(mut self) -> Option<String> {
        let ids: Vec<String> = self.outputs.keys().cloned().collect();
        for id in ids {
            if let Some(error) = self.remove(&id) {
                log::warn!("an output had failed: {error}");
            }
        }
        self.capture.stop()
    }
}

/// Which wanted devices should be playing: connected, and not the captured one.
fn playable(wanted: &[Wanted], present: &[String], source: &str) -> Vec<Wanted> {
    wanted.iter().filter(|w| w.id != source && present.contains(&w.id)).cloned().collect()
}

pub struct Engine {
    wanted: Vec<Wanted>,
    buffer_ms: u32,
    session: Option<Session>,
    last_source: String,
    /// Last message about each thing, so a repeated failure is reported once.
    said: HashMap<String, String>,
}

impl Engine {
    pub fn new(wanted: Vec<Wanted>, buffer_ms: u32) -> Self {
        let (session, last_source, said) = (None, String::new(), HashMap::new());
        Engine { wanted, buffer_ms, session, last_source, said }
    }

    /// Changes which devices get a copy. Delay and volume apply at once,
    /// devices added or removed take effect on the next `tick`.
    pub fn set_wanted(&mut self, wanted: Vec<Wanted>) {
        if let Some(session) = &self.session {
            for w in &wanted {
                if let Some(output) = session.outputs.get(&w.id) {
                    output.channel.lock().unwrap().set(w.volume, w.delay_ms);
                }
            }
        }
        self.wanted = wanted;
    }

    /// Peak of the captured audio, 0..1.
    pub fn source_level(&self) -> f32 {
        self.session.as_ref().map_or(0.0, |s| f32::from_bits(s.level.load(Ordering::Relaxed)))
    }

    /// Brings the running streams in line with the devices that exist now.
    /// Returns messages about what changed.
    // Polled twice a second; use device notifications if the gap is noticeable.
    pub fn tick(&mut self) -> Vec<String> {
        let mut log = Vec::new();
        if let Err(error) = self.reconcile(&mut log) {
            self.say("engine", format!("waiting for audio devices: {error}"), &mut log);
        }
        log
    }

    fn reconcile(&mut self, log: &mut Vec<String>) -> Res<()> {
        // With no default device, the old streams must not linger as if playing.
        let source_id = default_render_id().inspect_err(|_| self.stop())?;
        let present = render_devices()?
            .iter()
            .map(|device| device.get_id())
            .collect::<Result<Vec<_>, _>>()?;
        self.follow_source(&source_id, log)?;

        let play = playable(&self.wanted, &present, &source_id);
        self.drop_stopped(&play, log);
        self.start_missing(&play, log);
        self.forget_old_failures();
        Ok(())
    }

    /// Restarts capture when the default device changes or the stream fails.
    fn follow_source(&mut self, source_id: &str, log: &mut Vec<String>) -> Res<()> {
        let stale = self
            .session
            .as_ref()
            .is_some_and(|s| s.source_id != source_id || s.capture.is_finished());
        if stale {
            if let Some(error) = self.session.take().and_then(Session::close) {
                self.say("capture", format!("capture stopped: {error}"), log);
            }
        }
        // Only a different device resets what was said, so a capture that keeps
        // failing on one device is reported once.
        if self.last_source != source_id {
            self.said.clear();
            self.last_source = source_id.into();
        }
        if self.session.is_none() {
            let session = Session::start(source_id.into())?;
            let name = DeviceEnumerator::new()?.get_device(source_id)?.get_friendlyname()?;
            let Format { rate, channels, .. } = session.format;
            self.session = Some(session);
            self.say("source", format!("capturing {name} ({rate} Hz, {channels} ch)"), log);
        }
        Ok(())
    }

    /// Drops outputs that failed, vanished or became the captured device.
    fn drop_stopped(&mut self, play: &[Wanted], log: &mut Vec<String>) {
        let Some(session) = &mut self.session else { return };
        let gone: Vec<String> = session
            .outputs
            .iter()
            .filter(|(id, o)| o.worker.is_finished() || !play.iter().any(|w| &w.id == *id))
            .map(|(id, _)| id.clone())
            .collect();
        let stopped: Vec<(String, String)> = gone
            .into_iter()
            .map(|id| {
                let why = session.remove(&id).unwrap_or_else(|| "no longer available".into());
                (id, why)
            })
            .collect();
        for (id, why) in stopped {
            let message = format!("{} stopped: {why}", self.name(&id));
            self.say(&id, message, log);
        }
    }

    fn start_missing(&mut self, play: &[Wanted], log: &mut Vec<String>) {
        let Some(session) = &mut self.session else { return };
        for wanted in play {
            if session.outputs.contains_key(&wanted.id) {
                continue;
            }
            session.add(wanted, self.buffer_ms);
            // A device that keeps failing is retried every tick but announced once.
            if !self.said.get(&wanted.id).is_some_and(|last| last.contains("stopped:")) {
                log.push(format!("-> {} (+{} ms)", wanted.name, wanted.delay_ms));
            }
        }
    }

    fn forget_old_failures(&mut self) {
        let Some(session) = &mut self.session else { return };
        session.ticks += 1;
        if session.ticks == STABLE_TICKS {
            self.said.remove("capture");
        }
        for (id, output) in &mut session.outputs {
            output.ticks += 1;
            if output.ticks == STABLE_TICKS {
                self.said.remove(id);
            }
        }
    }

    fn name(&self, id: &str) -> String {
        self.wanted.iter().find(|w| w.id == id).map_or_else(|| id.into(), |w| w.name.clone())
    }

    fn say(&mut self, key: &str, message: String, log: &mut Vec<String>) {
        if self.said.get(key) != Some(&message) {
            log.push(message.clone());
            self.said.insert(key.into(), message);
        }
    }

    /// Id, name and buffer health of each playing output.
    pub fn stats(&self) -> Vec<(String, String, Stats)> {
        let Some(session) = &self.session else { return Vec::new() };
        session
            .outputs
            .iter()
            .map(|(id, o)| (id.clone(), self.name(id), o.channel.lock().unwrap().stats()))
            .collect()
    }

    pub fn stop(&mut self) {
        if let Some(error) = self.session.take().and_then(Session::close) {
            log::warn!("capture had failed: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: Vec<Wanted>) -> Vec<String> {
        list.into_iter().map(|w| w.name).collect()
    }

    #[test]
    fn outputs_follow_the_default_device_and_unplugging() {
        let wanted: Vec<Wanted> = ["speakers", "headphones"]
            .map(|n| Wanted { id: n.into(), name: n.into(), delay_ms: 0, volume: 1.0 })
            .into();
        let both: Vec<String> = vec!["speakers".into(), "headphones".into()];
        // Whichever is default is the source; the other one gets the copy.
        assert_eq!(names(playable(&wanted, &both, "speakers")), ["headphones"]);
        assert_eq!(names(playable(&wanted, &both, "headphones")), ["speakers"]);
        // Headphones unplugged: nothing to copy to until they return.
        assert!(playable(&wanted, &both[..1], "speakers").is_empty());
    }
}
