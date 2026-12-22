//! The capture and render threads.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use wasapi::*;

use crate::channel::Channel;
use crate::device::Res;
use crate::priority::AudioPriority;

/// Channels the capture thread feeds. Outputs come and go without restarting capture.
pub type Sinks = Arc<Mutex<HashMap<String, Arc<Mutex<Channel>>>>>;

/// Sample layout of the captured device. Outputs open with the same layout and
/// Windows converts to whatever each one needs, including surround downmix.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
    pub mask: u32,
}

impl Format {
    pub fn of_device(id: &str) -> Res<Format> {
        let device = DeviceEnumerator::new()?.get_device(id)?;
        let mix = device.get_iaudioclient()?.get_mixformat()?;
        Ok(Format {
            rate: mix.get_samplespersec(),
            channels: mix.get_nchannels(),
            mask: mix.get_dwchannelmask(),
        })
    }

    fn wave(&self) -> WaveFormat {
        let (rate, channels) = (self.rate as usize, usize::from(self.channels));
        WaveFormat::new(32, 32, SampleType::Float, rate, channels, Some(self.mask))
    }
}

pub struct Worker {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<Res<()>>,
}

impl Worker {
    pub fn spawn(body: impl FnOnce(&AtomicBool) -> Res<()> + Send + 'static) -> Worker {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let handle = thread::spawn(move || body(&flag));
        Worker { stop, handle }
    }

    pub fn is_finished(&self) -> bool {
        self.handle.is_finished()
    }

    /// Stops the thread and returns why it failed, if it did.
    pub fn stop(self) -> Option<String> {
        self.stop.store(true, Ordering::Relaxed);
        match self.handle.join() {
            Ok(result) => result.err().map(|error| error.to_string()),
            Err(_) => Some("thread panicked".into()),
        }
    }
}

fn open(id: &str, format: Format, direction: Direction) -> Res<(AudioClient, Handle)> {
    initialize_mta().ok()?;
    let device = DeviceEnumerator::new()?.get_device(id)?;
    let mut client = device.get_iaudioclient()?;
    let (period, _) = client.get_device_period()?;
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: period };
    client.initialize_client(&format.wave(), direction, mode, None)?;
    let event = client.set_get_eventhandle()?;
    Ok((client, event))
}

pub fn capture(
    id: &str,
    format: Format,
    sinks: &Sinks,
    level: &AtomicU32,
    stop: &AtomicBool,
) -> Res<()> {
    // A render device opened for capture is a loopback stream.
    let (client, event) = open(id, format, Direction::Capture)?;
    let reader = client.get_audiocaptureclient()?;
    let _priority = AudioPriority::for_this_thread();
    client.start_stream()?;

    let mut bytes = VecDeque::new();
    let mut samples: Vec<f32> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        // A timeout is normal: loopback delivers nothing while nothing is playing.
        // Real device failures surface from the packet calls below.
        let _ = event.wait_for_event(100);
        while reader.get_next_packet_size()?.unwrap_or(0) > 0 {
            reader.read_from_device_to_deque(&mut bytes)?;
        }
        take_samples(&mut bytes, &mut samples);
        let peak = samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        let last = f32::from_bits(level.load(Ordering::Relaxed));
        level.store(peak.max(last * 0.85).to_bits(), Ordering::Relaxed);
        // A mutex per output is enough; use a lock-free ring if profiling shows contention.
        for channel in sinks.lock().unwrap().values() {
            channel.lock().unwrap().push(&samples);
        }
    }
    client.stop_stream()?;
    Ok(())
}

/// Packets are whole frames, so `bytes` is always a multiple of four long.
fn take_samples(bytes: &mut VecDeque<u8>, samples: &mut Vec<f32>) {
    samples.clear();
    let (words, _) = bytes.make_contiguous().as_chunks::<4>();
    samples.extend(words.iter().map(|word| f32::from_le_bytes(*word)));
    bytes.clear();
}

pub fn render(id: &str, format: Format, channel: &Mutex<Channel>, stop: &AtomicBool) -> Res<()> {
    let (client, event) = open(id, format, Direction::Render)?;
    let writer = client.get_audiorenderclient()?;
    let _priority = AudioPriority::for_this_thread();
    client.start_stream()?;

    let mut samples: Vec<f32> = Vec::new();
    let mut bytes: Vec<u8> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        event.wait_for_event(2000)?;
        let space = client.get_available_space_in_frames()? as usize;
        if space == 0 {
            continue;
        }
        samples.resize(space * usize::from(format.channels), 0.0);
        channel.lock().unwrap().pull(&mut samples);
        bytes.clear();
        bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        writer.write_to_device(&bytes, None)?;
    }
    client.stop_stream()?;
    Ok(())
}
