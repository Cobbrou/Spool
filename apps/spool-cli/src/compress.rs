//! `spool compress` subcommand: re-encodes one clip or all eligible library
//! clips in place to HEVC or AV1 on the GPU (LIB-10).

use std::path::Path;

use anyhow::{Context, bail};
use spool_core::config::{CompressionCodec, CompressionQuality};
#[cfg(target_os = "windows")]
use spool_library::{Library, Query};

use crate::storage;

const BYTES_PER_MB: f64 = 1e6;

struct CompressArgs<'a> {
    target: Option<&'a str>,
    all: bool,
    codec: CompressionCodec,
    quality: CompressionQuality,
    after_hours: u32,
}

fn parse_args<'a>(
    args: &[&'a str],
    default_codec: CompressionCodec,
    default_quality: CompressionQuality,
    default_after_hours: u32,
) -> anyhow::Result<CompressArgs<'a>> {
    let mut parsed = CompressArgs {
        target: None,
        all: false,
        codec: default_codec,
        quality: default_quality,
        after_hours: default_after_hours,
    };

    let mut idx = 0;
    while idx < args.len() {
        match args[idx] {
            "--all" => {
                parsed.all = true;
                idx += 1;
            }
            "--codec" => {
                let val = args
                    .get(idx + 1)
                    .context("`--codec` requires `hevc` or `av1`")?;
                parsed.codec = val.parse().map_err(anyhow::Error::msg)?;
                idx += 2;
            }
            "--quality" => {
                let val = args
                    .get(idx + 1)
                    .context("`--quality` requires `low`, `medium`, `high` or `ultra`")?;
                parsed.quality = val.parse().map_err(anyhow::Error::msg)?;
                idx += 2;
            }
            "--after-hours" => {
                let val = args
                    .get(idx + 1)
                    .context("`--after-hours` requires a non-negative number of hours")?;
                parsed.after_hours = val
                    .parse()
                    .map_err(|_| anyhow::anyhow!("`{val}` is not a valid number of hours"))?;
                idx += 2;
            }
            other if other.starts_with('-') => bail!("unknown option `{other}`"),
            other => {
                if parsed.target.replace(other).is_some() {
                    bail!("unexpected argument `{other}`");
                }
                idx += 1;
            }
        }
    }

    if parsed.all == parsed.target.is_some() {
        bail!(
            "usage: spool compress (<clip> | --all) [--codec hevc|av1] [--quality low|medium|high|ultra] [--after-hours <N>]"
        );
    }

    Ok(parsed)
}

#[cfg(target_os = "windows")]
fn saved_percent(old_bytes: u64, new_bytes: u64) -> f64 {
    if old_bytes == 0 {
        return 0.0;
    }
    (old_bytes.saturating_sub(new_bytes) as f64 / old_bytes as f64) * 100.0
}

pub fn run(args: &[&str]) -> anyhow::Result<()> {
    let cfg = storage::load_config().unwrap_or_default();
    let parsed = parse_args(
        args,
        cfg.compression.codec,
        cfg.compression.quality,
        cfg.compression.after_hours,
    )?;

    #[cfg(not(target_os = "windows"))]
    {
        let _ = parsed;
        bail!("compressing clips needs FFmpeg and Media Foundation: Windows only so far");
    }

    #[cfg(target_os = "windows")]
    {
        use spool_export::CompressOptions;

        let db =
            spool_core::paths::library_db().context("cannot find the user's local data folder")?;
        let library = if db.exists() {
            Some(Library::open(&db)?)
        } else {
            None
        };
        let options = CompressOptions {
            codec: parsed.codec,
            quality: parsed.quality,
            adapter: cfg.video.adapter,
        };

        if parsed.all {
            let library = library.context("no library index yet: start spoold first")?;
            let mut rules = cfg.compression.clone();
            rules.codec = parsed.codec;
            rules.quality = parsed.quality;
            rules.after_hours = parsed.after_hours;
            return compress_all(&library, &rules, options);
        }

        let Some(spec) = parsed.target else {
            bail!("missing clip path or ID");
        };
        compress_one(library.as_ref(), spec, options)
    }
}

#[cfg(target_os = "windows")]
fn compress_all(
    library: &Library,
    rules: &spool_core::config::Compression,
    options: spool_export::CompressOptions,
) -> anyhow::Result<()> {
    use spool_export::CompressOutcome;

    let candidates = library.compression_candidates(rules, jiff::Timestamp::now())?;
    if candidates.is_empty() {
        println!("No eligible clips to compress.");
        return Ok(());
    }
    println!(
        "Compressing {} clip(s) to {} ({})…",
        candidates.len(),
        options.codec.as_str(),
        options.quality.as_str()
    );
    let mut compressed = 0usize;
    let mut total_saved: u64 = 0;
    for clip in &candidates {
        match spool_export::compress(&clip.path, options)? {
            CompressOutcome::Compressed {
                old_bytes,
                new_bytes,
                codec: actual,
                hdr,
            } => {
                let _ = library.record_compressed(clip, actual.as_str(), hdr);
                let saved = old_bytes.saturating_sub(new_bytes);
                let pct = saved_percent(old_bytes, new_bytes);
                total_saved = total_saved.saturating_add(saved);
                compressed += 1;
                println!(
                    "  {} ({:.1} MB -> {:.1} MB, -{pct:.0}%)",
                    clip.path.display(),
                    old_bytes as f64 / BYTES_PER_MB,
                    new_bytes as f64 / BYTES_PER_MB
                );
            }
            CompressOutcome::NotSmaller { .. } => {
                println!("  {} (kept original: not smaller)", clip.path.display());
            }
        }
    }
    println!(
        "Done: compressed {compressed}/{} clip(s), saved {:.1} MB.",
        candidates.len(),
        total_saved as f64 / BYTES_PER_MB
    );
    Ok(())
}

#[cfg(target_os = "windows")]
fn compress_one(
    library: Option<&Library>,
    spec: &str,
    options: spool_export::CompressOptions,
) -> anyhow::Result<()> {
    use spool_export::CompressOutcome;

    let path = if Path::new(spec).exists() {
        std::path::PathBuf::from(spec)
    } else if let Some(lib) = library {
        let clips = lib.list(&Query::default())?;
        clips
            .into_iter()
            .find(|c| c.sidecar.id == spec)
            .map(|c| c.path)
            .ok_or_else(|| anyhow::anyhow!("clip `{spec}` not found"))?
    } else {
        bail!("clip `{spec}` not found");
    };

    println!(
        "Compressing {} to {} ({})…",
        path.display(),
        options.codec.as_str(),
        options.quality.as_str()
    );
    match spool_export::compress(&path, options)? {
        CompressOutcome::Compressed {
            old_bytes,
            new_bytes,
            codec: actual,
            hdr,
        } => {
            spool_library::record_compressed_path(library, &path, actual.as_str(), hdr)?;
            let pct = saved_percent(old_bytes, new_bytes);
            println!(
                "Compressed {} to {}: {:.1} MB -> {:.1} MB (-{pct:.0}%)",
                path.display(),
                actual.as_str(),
                old_bytes as f64 / BYTES_PER_MB,
                new_bytes as f64 / BYTES_PER_MB
            );
        }
        CompressOutcome::NotSmaller {
            old_bytes,
            new_bytes,
        } => {
            println!(
                "Kept original {}: re-encoded output ({:.1} MB) was not smaller than original ({:.1} MB)",
                path.display(),
                new_bytes as f64 / BYTES_PER_MB,
                old_bytes as f64 / BYTES_PER_MB
            );
        }
    }
    Ok(())
}
