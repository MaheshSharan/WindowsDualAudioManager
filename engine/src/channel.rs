//! One output's buffer: delay, drift correction and underrun handling. No Windows code here.
//! Samples are interleaved; a "frame" is one sample per channel.

use std::collections::VecDeque;

/// Largest speed change used to follow clock drift (0.5%, below audible pitch change for most).
const MAX_CORRECTION: f64 = 0.005;

#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub fill_ms: f64,
    pub correction_ppm: f64,
    pub dropouts: u64,
    pub overflows: u64,
    /// Recent peak of what is being played, 0..1, falling off over a few blocks.
    pub level: f32,
}

pub struct Channel {
    queue: VecDeque<f32>,
    channels: usize,
    rate: f64,
    /// Frames held back before playback. Base buffer plus the user's delay.
    target: usize,
    /// Read position between the second and third queued frames.
    frac: f64,
    ratio: f64,
    smoothed_fill: f64,
    playing: bool,
    /// Blocks pulled since the source last delivered anything.
    starved: usize,
    dropouts: u64,
    overflows: u64,
    buffer_ms: u32,
    gain: f32,
    level: f32,
}

impl Channel {
    pub fn new(sample_rate: u32, channels: usize, buffer_ms: u32, delay_ms: u32) -> Self {
        let rate = f64::from(sample_rate);
        let target = (rate * f64::from(buffer_ms + delay_ms) / 1000.0) as usize;
        Channel {
            queue: VecDeque::with_capacity(target * 3 * channels),
            channels,
            rate,
            target,
            frac: 0.0,
            ratio: 1.0,
            smoothed_fill: target as f64,
            playing: false,
            starved: 0,
            dropouts: 0,
            overflows: 0,
            buffer_ms,
            gain: 1.0,
            level: 0.0,
        }
    }

    /// Volume (0..1) and delay, changeable while playing.
    pub fn set(&mut self, volume: f32, delay_ms: u32) {
        self.gain = volume.clamp(0.0, 1.0);
        let target = (self.rate * f64::from(self.buffer_ms + delay_ms) / 1000.0) as usize;
        if target == self.target {
            return;
        }
        // Move the queue with the target, or the drift control would take minutes to get there.
        if self.playing {
            if target > self.target {
                for _ in 0..(target - self.target) * self.channels {
                    self.queue.push_front(0.0);
                }
            } else {
                self.keep_last(self.frames().saturating_sub(self.target - target));
            }
            self.smoothed_fill += target as f64 - self.target as f64;
        }
        self.target = target;
    }

    fn frames(&self) -> usize {
        self.queue.len() / self.channels
    }

    fn keep_last(&mut self, frames: usize) {
        let extra = self.frames().saturating_sub(frames);
        self.queue.drain(..extra * self.channels);
    }

    pub fn push(&mut self, samples: &[f32]) {
        if !samples.is_empty() {
            self.starved = 0;
        }
        self.queue.extend(samples);
        // A stalled output must not build up latency: jump back to the target.
        let limit = self.target * 2 + (self.rate / 10.0) as usize;
        if self.frames() > limit {
            self.keep_last(self.target);
            self.smoothed_fill = self.target as f64;
            // Before playback starts this is just the output still opening, not a skip.
            if self.playing {
                self.overflows += 1;
            }
        }
    }

    /// Fills `out`, with silence while waiting for the buffer to reach its target.
    pub fn pull(&mut self, out: &mut [f32]) {
        self.fill(out);
        let mut peak = 0.0f32;
        for sample in out {
            *sample *= self.gain;
            peak = peak.max(sample.abs());
        }
        self.level = peak.max(self.level * 0.85);
    }

    fn fill(&mut self, out: &mut [f32]) {
        let ch = self.channels;
        let wanted = out.len() / ch;
        self.starved += 1;
        if !self.playing {
            self.finish_short_sound(wanted);
            if self.frames() < self.target + wanted {
                out.fill(0.0);
                return;
            }
            // Start exactly at the target so the delay is the one asked for.
            self.keep_last(self.target + wanted);
            self.smoothed_fill = self.frames() as f64;
            self.playing = true;
        }

        // Aim for target + one block before reading, which is where priming starts.
        self.smoothed_fill += 0.05 * (self.frames() as f64 - self.smoothed_fill);
        let error_seconds = (self.smoothed_fill - (self.target + wanted) as f64) / self.rate;
        self.ratio = 1.0 + (error_seconds * 0.1).clamp(-MAX_CORRECTION, MAX_CORRECTION);

        for i in 0..wanted {
            if self.frames() < 4 {
                out[i * ch..].fill(0.0);
                // The last few frames are too short to interpolate, and must not look
                // like a new short sound.
                self.queue.clear();
                self.playing = false;
                self.ratio = 1.0;
                self.dropouts += 1;
                return;
            }
            let t = self.frac as f32;
            for c in 0..ch {
                out[i * ch + c] = catmull_rom(
                    self.queue[c],
                    self.queue[ch + c],
                    self.queue[2 * ch + c],
                    self.queue[3 * ch + c],
                    t,
                );
            }
            self.frac += self.ratio;
            while self.frac >= 1.0 {
                self.queue.drain(..ch);
                self.frac -= 1.0;
            }
        }
    }

    /// The source delivers nothing while silent, so a sound shorter than the delay
    /// would wait for the next one. Stand in the missing silence: before the sound
    /// for the delay still to run, the rest after it.
    fn finish_short_sound(&mut self, wanted: usize) {
        let deficit = (self.target + wanted).saturating_sub(self.frames());
        if self.starved <= 2 || self.queue.is_empty() || deficit == 0 {
            return;
        }
        let before = deficit.saturating_sub(self.starved * wanted);
        for _ in 0..before * self.channels {
            self.queue.push_front(0.0);
        }
        let after = (deficit - before) * self.channels;
        self.queue.extend(std::iter::repeat_n(0.0, after));
    }

    pub fn stats(&self) -> Stats {
        Stats {
            fill_ms: self.frames() as f64 * 1000.0 / self.rate,
            correction_ppm: (self.ratio - 1.0) * 1e6,
            dropouts: self.dropouts,
            overflows: self.overflows,
            level: self.level,
        }
    }
}

// Cubic interpolation is enough here; use rubato's sinc resampler if listening tests show artefacts.
fn catmull_rom(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const BLOCK: usize = 480;

    fn channel(channels: usize, delay_ms: u32) -> Channel {
        Channel::new(RATE, channels, 40, delay_ms)
    }

    /// First output block that contains audio sent from the very first frame.
    fn blocks_until_audio(delay_ms: u32) -> usize {
        let mut channel = channel(2, delay_ms);
        let mut out = [0.0; BLOCK * 2];
        for block in 1..1000 {
            channel.push(&[0.5; BLOCK * 2]);
            channel.pull(&mut out);
            if out.iter().any(|&sample| sample != 0.0) {
                return block;
            }
        }
        panic!("audio never started");
    }

    #[test]
    fn delay_holds_audio_back_by_the_requested_time() {
        // 10 ms per block, so 200 ms of extra delay is 20 more blocks.
        assert_eq!(blocks_until_audio(200) - blocks_until_audio(0), 20);
    }

    #[test]
    fn surround_channels_stay_in_their_own_lanes() {
        let mut channel = channel(6, 0);
        let block: Vec<f32> = (0..BLOCK * 6).map(|i| (i % 6) as f32 / 10.0).collect();
        let mut out = vec![0.0; BLOCK * 6];
        for _ in 0..20 {
            channel.push(&block);
            channel.pull(&mut out);
        }
        for (i, &sample) in out.iter().enumerate() {
            assert!((sample - (i % 6) as f32 / 10.0).abs() < 1e-6);
        }
    }

    #[test]
    fn follows_a_fast_or_slow_source_clock_without_dropouts() {
        for extra_frames_per_100_blocks in [-10i64, 10] {
            // 10 frames per 48000 is about 208 ppm of drift.
            let mut channel = channel(2, 0);
            let mut out = [0.0; BLOCK * 2];
            for block in 0..60_000i64 {
                let extra = if block % 100 == 0 { extra_frames_per_100_blocks } else { 0 };
                channel.push(&vec![0.1; (BLOCK as i64 + extra) as usize * 2]);
                channel.pull(&mut out);
            }
            let stats = channel.stats();
            assert_eq!((stats.dropouts, stats.overflows), (0, 0));
            assert!((stats.fill_ms - 40.0).abs() < 10.0, "fill {}", stats.fill_ms);
        }
    }

    #[test]
    fn recovers_after_the_source_goes_silent() {
        let mut channel = channel(2, 0);
        let mut out = [0.0; BLOCK * 2];
        for _ in 0..20 {
            channel.push(&[0.5; BLOCK * 2]);
            channel.pull(&mut out);
        }
        for _ in 0..20 {
            channel.pull(&mut out);
        }
        assert_eq!(channel.stats().dropouts, 1);
        assert!(out.iter().all(|&sample| sample == 0.0));
        for _ in 0..20 {
            channel.push(&[0.5; BLOCK * 2]);
            channel.pull(&mut out);
        }
        assert!((out[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_slow_start_is_not_counted_as_a_skip() {
        let mut channel = channel(2, 0);
        for _ in 0..100 {
            channel.push(&[0.0; BLOCK * 2]);
        }
        let stats = channel.stats();
        assert_eq!(stats.overflows, 0);
        assert!(stats.fill_ms <= 180.0);
    }

    #[test]
    fn delay_and_volume_change_while_playing() {
        let mut channel = channel(2, 0);
        let mut out = [0.0; BLOCK * 2];
        let run = |channel: &mut Channel, out: &mut [f32]| {
            channel.push(&[0.5; BLOCK * 2]);
            channel.pull(out);
        };
        for _ in 0..20 {
            run(&mut channel, &mut out);
        }
        channel.set(0.5, 100);
        for _ in 0..50 {
            run(&mut channel, &mut out);
        }
        assert!((out[0] - 0.25).abs() < 1e-6);
        assert!((channel.stats().fill_ms - 140.0).abs() < 10.0);
        channel.set(1.0, 0);
        run(&mut channel, &mut out);
        assert!((channel.stats().fill_ms - 40.0).abs() < 10.0);
        assert_eq!((channel.stats().dropouts, channel.stats().overflows), (0, 0));
    }

    #[test]
    fn a_sound_shorter_than_the_delay_still_plays_on_time() {
        let mut channel = channel(2, 500);
        let mut out = [0.0; BLOCK * 2];
        channel.push(&[0.5; BLOCK * 2]);
        let heard: Vec<usize> = (0..200)
            .filter(|_| {
                channel.pull(&mut out);
                out.iter().any(|&s| s > 0.1)
            })
            .collect();
        // 40 ms buffer plus 500 ms delay is 54 blocks of 10 ms.
        assert!(!heard.is_empty() && heard.len() <= 2, "{heard:?}");
        assert!((50..=58).contains(&heard[0]), "{heard:?}");
    }

    #[test]
    fn stalled_output_does_not_build_up_latency() {
        let mut channel = channel(2, 0);
        let mut out = [0.0; BLOCK * 2];
        for _ in 0..10 {
            channel.push(&[0.0; BLOCK * 2]);
            channel.pull(&mut out);
        }
        for _ in 0..100 {
            channel.push(&[0.0; BLOCK * 2]);
        }
        let stats = channel.stats();
        assert!(stats.overflows > 0);
        assert!(stats.fill_ms <= 180.0);
    }
}
