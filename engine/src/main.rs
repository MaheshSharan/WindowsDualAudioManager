//! Command-line front end for the engine, for diagnosing audio problems.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use audiodual::device::{default_render_id, render_devices, Res};
use audiodual::engine::{Engine, Wanted};
use wasapi::initialize_mta;

const USAGE: &str = "usage:
  audiodual list
  audiodual run <number>[:delay_ms] ... [--buffer ms] [--seconds n]

List every device you want to hear audio on. Whichever one is the Windows
default plays directly; the others get a copy, held back by their delay.";

struct Stderr;

impl log::Log for Stderr {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        eprintln!("{}: {}", record.level(), record.args());
    }
    fn flush(&self) {}
}

struct Options {
    buffer_ms: u32,
    seconds: Option<u64>,
    /// Device number and delay in milliseconds.
    selected: Vec<(usize, u32)>,
}

fn parse(args: &[String]) -> Res<Options> {
    let mut options = Options { buffer_ms: 40, seconds: None, selected: Vec::new() };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--buffer" => options.buffer_ms = args.next().ok_or(USAGE)?.parse()?,
            "--seconds" => options.seconds = Some(args.next().ok_or(USAGE)?.parse()?),
            spec => {
                let (number, delay) = spec.split_once(':').unwrap_or((spec, "0"));
                options.selected.push((number.parse()?, delay.parse()?));
            }
        }
    }
    if options.selected.is_empty() {
        return Err(USAGE.into());
    }
    let too_long = options.selected.iter().any(|&(_, delay)| delay > 2000);
    if !(10..=500).contains(&options.buffer_ms) || too_long {
        return Err("buffer must be 10-500 ms and delay at most 2000 ms".into());
    }
    Ok(options)
}

fn list() -> Res<()> {
    let default_id = default_render_id()?;
    for (number, device) in render_devices()?.iter().enumerate() {
        let format = device.get_iaudioclient()?.get_mixformat()?;
        let mark = if device.get_id()? == default_id { "  (default, captured)" } else { "" };
        println!(
            "{number}: {} [{} Hz, {} ch]{mark}",
            device.get_friendlyname()?,
            format.get_samplespersec(),
            format.get_nchannels(),
        );
    }
    Ok(())
}

fn wanted(selected: &[(usize, u32)]) -> Res<Vec<Wanted>> {
    let devices = render_devices()?;
    let mut wanted: Vec<Wanted> = Vec::new();
    for &(number, delay_ms) in selected {
        let device = devices.get(number).ok_or(format!("no device {number}"))?;
        let id = device.get_id()?;
        if wanted.iter().any(|w| w.id == id) {
            return Err(format!("device {number} is listed twice").into());
        }
        wanted.push(Wanted { id, name: device.get_friendlyname()?, delay_ms, volume: 1.0 });
    }
    Ok(wanted)
}

fn run(args: &[String]) -> Res<()> {
    let options = parse(args)?;
    let stop = Arc::new(AtomicBool::new(false));
    let on_ctrl_c = stop.clone();
    ctrlc::set_handler(move || on_ctrl_c.store(true, Ordering::Relaxed))?;

    let mut engine = Engine::new(wanted(&options.selected)?, options.buffer_ms);
    let limit = options.seconds.map(Duration::from_secs);
    let started = Instant::now();
    let mut ticks = 0u64;
    while !stop.load(Ordering::Relaxed) && !limit.is_some_and(|l| started.elapsed() >= l) {
        for message in engine.tick() {
            println!("{message}");
        }
        thread::sleep(Duration::from_millis(500));
        ticks += 1;
        if ticks.is_multiple_of(4) {
            print_stats(&engine);
        }
    }
    engine.stop();
    Ok(())
}

fn print_stats(engine: &Engine) {
    for (_, name, stats) in engine.stats() {
        println!(
            "   {name}: buffered {:6.1} ms  correction {:+6.0} ppm  dropouts {}  overflows {}",
            stats.fill_ms, stats.correction_ppm, stats.dropouts, stats.overflows,
        );
    }
}

fn main() -> Res<()> {
    log::set_logger(&Stderr).map_err(|e| e.to_string())?;
    log::set_max_level(log::LevelFilter::Info);
    initialize_mta().ok()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((command, _)) if command == "list" => list(),
        Some((command, rest)) if command == "run" => run(rest),
        _ => Err(USAGE.into()),
    }
}
