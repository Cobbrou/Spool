//! Spike 5: a Tauri 2 + Svelte 5 window that plays a local clip through the
//! webview's `<video>` (asset protocol) and reports playback measurements.
//!
//! `spike-tauri [clip.mp4] [--seconds N]`: prints `ready <unix ms>` once the
//! page is painted; with a clip, plays it for N seconds, prints
//! `report <json>` and exits.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager, State};

struct Args {
    clip: Option<String>,
    seconds: f64,
}

#[tauri::command]
fn config(args: State<'_, Args>) -> Value {
    json!({ "clip": args.clip, "seconds": args.seconds })
}

#[tauri::command]
fn ready() {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    println!("ready {ms}");
}

#[tauri::command]
fn report(app: AppHandle, report: Value) {
    println!("report {report}");
    app.exit(0);
}

fn parse_args() -> std::io::Result<Args> {
    let mut args = Args {
        clip: None,
        seconds: 20.0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        if arg == "--seconds" {
            args.seconds = it.next().and_then(|s| s.parse().ok()).unwrap_or(20.0);
        } else {
            // Absolute path without the `\?\` prefix `canonicalize` adds:
            // the webview turns it into an asset URL.
            args.clip = Some(std::path::absolute(arg)?.to_string_lossy().into_owned());
        }
    }
    Ok(args)
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(e) => {
            eprintln!("invalid clip path: {e}");
            std::process::exit(2);
        }
    };
    let clip = args.clip.clone();
    let result = tauri::Builder::default()
        .setup(move |app| {
            // Only the clip given on the command line is readable by the page.
            if let Some(clip) = &clip {
                app.asset_protocol_scope().allow_file(clip)?;
            }
            Ok(())
        })
        .manage(args)
        .invoke_handler(tauri::generate_handler![config, ready, report])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("spike-tauri failed: {e}");
        std::process::exit(1);
    }
}
