//! Runs the replay pipeline for a while without saving anything, then prints
//! its frame counters: what `tools/bench-game/measure.ps1` runs next to the
//! stand-in game to measure what capture costs it.
//!
//! cargo run -p spool-pipeline --release --example capture -- --window bench-game.exe \
//!     [--seconds 30] [--settle 0] [--adapter 1] [--backend auto|wgc|dxgi] [--fps 60] [--kbps 20000] [--interval-ms 13]

#[cfg(not(windows))]
fn main() {
    eprintln!("the capture example only runs on Windows");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;

    use spool_pipeline::{
        CaptureBackend, ColorPipeline, Config, Pipeline, RateControl, VideoCodec, VideoSettings,
    };

    let mut config = Config {
        window: None,
        monitor: None,
        backend: CaptureBackend::Auto,
        cursor: false,
        adapter: 0,
        video: VideoSettings {
            width: 1920,
            height: 1080,
            fps: 60,
            codec: VideoCodec::H264,
            rate: RateControl::Cbr(20_000_000),
            color: ColorPipeline::Sdr,
        },
        min_update_interval: None,
        audio: Vec::new(),
        audio_bitrate: 160_000,
        buffer: Duration::from_secs(30),
        max_buffer_bytes: 512 << 20,
        disk_buffer: None,
        pause: None,
        auto_pause: None,
        mic_muted: None,
    };
    let mut seconds = 30.0;
    let mut settle = 0.0;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--window" => config.window = Some(value),
            "--backend" => {
                config.backend = match value.as_str() {
                    "wgc" => CaptureBackend::Wgc,
                    "dxgi" => CaptureBackend::Dxgi,
                    _ => CaptureBackend::Auto,
                }
            }
            "--seconds" => seconds = value.parse()?,
            "--settle" => settle = value.parse()?,
            "--adapter" => config.adapter = value.parse()?,
            "--fps" => config.video.fps = value.parse()?,
            "--kbps" => config.video.rate = RateControl::Cbr(value.parse::<i64>()? * 1000),
            "--interval-ms" => {
                config.min_update_interval =
                    Some(Duration::from_secs_f64(value.parse::<f64>()? / 1000.0));
            }
            _ => return Err(format!("unknown flag {flag}").into()),
        }
    }

    let pipeline = Pipeline::start(&config)?;
    // Counted from `settle` seconds on, once the game renders.
    std::thread::sleep(Duration::from_secs_f64(settle));
    let counters = |p: &Pipeline| {
        [
            p.encoded_frames(),
            p.skipped_frames(),
            p.duplicated_frames(),
        ]
    };
    let start = counters(&pipeline);
    std::thread::sleep(Duration::from_secs_f64(seconds - settle));
    let end = counters(&pipeline);
    println!(
        "encoded={} skipped={} duplicated={}",
        end[0] - start[0],
        end[1] - start[1],
        end[2] - start[2]
    );
    pipeline.stop()?;
    Ok(())
}
