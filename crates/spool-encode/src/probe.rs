//! Automatic encoder & hardware capability probing (ENC-09):
//! discovers available GPUs, probes which hardware H.264 encoders can open on
//! each adapter, and recommends capture/encoding settings suited to the
//! machine.

use serde::{Deserialize, Serialize};
use spool_core::config::{Quality, RateControl, VideoCodec};

/// A display attached to a probed graphics adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbedDisplay {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: Option<u32>,
    pub main: bool,
    #[serde(default)]
    pub hdr: bool,
}

/// Capabilities of one graphics adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbedAdapter {
    pub index: u32,
    pub name: String,
    pub driver: Option<String>,
    pub dedicated_mb: usize,
    pub software: bool,
    /// Name of the working hardware H.264 encoder (`h264_nvenc`, `h264_amf`,
    /// `h264_qsv`), or `None` if unavailable on this adapter.
    pub hardware_encoder: Option<String>,
    /// Video codecs with a working hardware encoder on this adapter
    /// (ENC-05 H.264, ENC-06 HEVC, ENC-07 AV1).
    #[serde(default)]
    pub supported_codecs: Vec<VideoCodec>,
    pub displays: Vec<ProbedDisplay>,
}

/// Suggested capture and encoding settings based on the probed hardware.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecommendedSettings {
    pub adapter: u32,
    /// Name of the encoder expected to run (`h264_nvenc`, `h264_amf`,
    /// `h264_qsv`, or `libx264`).
    pub encoder: String,
    pub hardware: bool,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub quality: Quality,
    pub rate_control: RateControl,
}

/// Complete capability probe result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeReport {
    pub adapters: Vec<ProbedAdapter>,
    pub software_fallback: bool,
    pub recommended: RecommendedSettings,
}

/// Picks the best adapter and capture settings from a list of probed adapters.
pub fn recommend(adapters: &[ProbedAdapter]) -> RecommendedSettings {
    // Pick the strongest adapter with a working hardware encoder:
    // prefer discrete GPUs (>= 2 GiB VRAM, non-software) and more VRAM.
    let best_hw = adapters
        .iter()
        .filter(|a| !a.software && a.hardware_encoder.is_some())
        .max_by_key(|a| {
            let discrete = u8::from(a.dedicated_mb >= 2048);
            let vendor_rank: u8 = match a.hardware_encoder.as_deref() {
                Some("h264_nvenc") => 3,
                Some("h264_amf") => 2,
                Some("h264_qsv") => 1,
                _ => 0,
            };
            (discrete, vendor_rank, a.dedicated_mb)
        });

    let main_display = adapters
        .iter()
        .flat_map(|a| a.displays.iter())
        .find(|d| d.main)
        .or_else(|| adapters.iter().flat_map(|a| a.displays.iter()).next());

    let Some(adapter) = best_hw else {
        // Software fallback (libx264): keep CPU cost modest.
        return RecommendedSettings {
            adapter: 0,
            encoder: "libx264".into(),
            hardware: false,
            width: 1280,
            height: 720,
            fps: 30,
            quality: Quality::Low,
            rate_control: RateControl::Vbr,
        };
    };

    let encoder = adapter
        .hardware_encoder
        .clone()
        .unwrap_or_else(|| "libx264".into());

    // Recommend up to 4K60 on high-VRAM discrete GPUs (>= 8 GiB), 1440p60 on
    // strong discrete GPUs (>= 4 GiB), and 1080p60 on smaller/integrated GPUs.
    let discrete_strong = adapter.dedicated_mb >= 4096;
    let discrete_4k = adapter.dedicated_mb >= 8192;
    let (width, height) = match main_display {
        Some(d) if d.width >= 3840 && d.height >= 2160 && discrete_4k => (3840, 2160),
        Some(d) if d.width >= 2560 && d.height >= 1440 && discrete_strong => (2560, 1440),
        Some(d) if d.width >= 1920 && d.height >= 1080 => (1920, 1080),
        Some(d) if d.width >= 1280 && d.height >= 720 => {
            // Round down to even dimensions for NV12 / H.264.
            (d.width & !1, d.height & !1)
        }
        _ => (1920, 1080),
    };

    let fps = match main_display.and_then(|d| d.refresh_hz) {
        Some(hz) if hz < 50 => 30,
        _ => 60,
    };

    let quality = if discrete_strong {
        Quality::High
    } else {
        Quality::Medium
    };

    RecommendedSettings {
        adapter: adapter.index,
        encoder,
        hardware: true,
        width,
        height,
        fps,
        quality,
        rate_control: RateControl::Vbr,
    }
}

/// Probes all local GPUs and hardware encoders on Windows (ENC-09).
#[cfg(target_os = "windows")]
pub fn probe() -> ProbeReport {
    let raw_adapters = spool_gpu::adapters::adapters().unwrap_or_default();
    let mut probed = Vec::with_capacity(raw_adapters.len());

    for a in raw_adapters {
        let (hardware_encoder, supported_codecs) = if a.software {
            (None, Vec::new())
        } else if let Ok(device) = spool_gpu::d3d11::create_device(a.index) {
            let mut supported = Vec::new();
            let mut h264_name = None;
            for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1] {
                if let Ok(name) = crate::ffmpeg::VideoEncoder::probe_hardware(&device, codec) {
                    if codec == VideoCodec::H264 {
                        h264_name = Some(name.to_owned());
                    }
                    supported.push(codec);
                }
            }
            (h264_name, supported)
        } else {
            (None, Vec::new())
        };
        let displays = a
            .displays
            .into_iter()
            .map(|d| ProbedDisplay {
                name: d.name,
                width: u32::try_from(d.width).unwrap_or(0),
                height: u32::try_from(d.height).unwrap_or(0),
                refresh_hz: d.refresh_hz,
                main: d.main,
                hdr: d.hdr,
            })
            .collect();
        probed.push(ProbedAdapter {
            index: a.index,
            name: a.name,
            driver: a.driver,
            dedicated_mb: a.dedicated_mb,
            software: a.software,
            hardware_encoder,
            supported_codecs,
            displays,
        });
    }

    let software_fallback = crate::ffmpeg::VideoEncoder::has_software_encoder();
    let recommended = recommend(&probed);
    ProbeReport {
        adapters: probed,
        software_fallback,
        recommended,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(w: u32, h: u32, hz: u32, main: bool) -> ProbedDisplay {
        ProbedDisplay {
            name: r"\\.\DISPLAY1".into(),
            width: w,
            height: h,
            refresh_hz: Some(hz),
            main,
            hdr: false,
        }
    }

    #[test]
    fn prefers_discrete_gpu_over_integrated_and_suggests_1440p_high() {
        let adapters = vec![
            ProbedAdapter {
                index: 0,
                name: "Intel Iris Xe".into(),
                driver: None,
                dedicated_mb: 128,
                software: false,
                hardware_encoder: Some("h264_qsv".into()),
                supported_codecs: vec![VideoCodec::H264],
                displays: vec![display(2560, 1440, 144, true)],
            },
            ProbedAdapter {
                index: 1,
                name: "NVIDIA GeForce RTX 4070".into(),
                driver: Some("32.0.15.6094".into()),
                dedicated_mb: 12000,
                software: false,
                hardware_encoder: Some("h264_nvenc".into()),
                supported_codecs: vec![VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1],
                displays: vec![],
            },
        ];

        let rec = recommend(&adapters);
        assert_eq!(rec.adapter, 1);
        assert_eq!(rec.encoder, "h264_nvenc");
        assert!(rec.hardware);
        assert_eq!((rec.width, rec.height, rec.fps), (2560, 1440, 60));
        assert_eq!(rec.quality, Quality::High);
    }

    #[test]
    fn integrated_gpu_caps_at_1080p_medium() {
        let adapters = vec![ProbedAdapter {
            index: 0,
            name: "Intel UHD Graphics".into(),
            driver: None,
            dedicated_mb: 128,
            software: false,
            hardware_encoder: Some("h264_qsv".into()),
            supported_codecs: vec![VideoCodec::H264],
            displays: vec![display(2560, 1440, 60, true)],
        }];

        let rec = recommend(&adapters);
        assert_eq!(rec.adapter, 0);
        assert_eq!(rec.encoder, "h264_qsv");
        assert_eq!((rec.width, rec.height, rec.fps), (1920, 1080, 60));
        assert_eq!(rec.quality, Quality::Medium);
    }

    #[test]
    fn recommends_4k_on_high_vram_gpu_with_4k_display() {
        let adapters = vec![ProbedAdapter {
            index: 0,
            name: "NVIDIA GeForce RTX 4080".into(),
            driver: None,
            dedicated_mb: 16384,
            software: false,
            hardware_encoder: Some("h264_nvenc".into()),
            supported_codecs: vec![VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1],
            displays: vec![display(3840, 2160, 144, true)],
        }];

        let rec = recommend(&adapters);
        assert_eq!((rec.width, rec.height, rec.fps), (3840, 2160, 60));
        assert_eq!(rec.quality, Quality::High);

        // A 4 GiB discrete GPU stays at 1440p on a 4K display.
        let mid = vec![ProbedAdapter {
            dedicated_mb: 4096,
            ..adapters[0].clone()
        }];
        let rec = recommend(&mid);
        assert_eq!((rec.width, rec.height, rec.fps), (2560, 1440, 60));
    }

    #[test]
    fn falls_back_to_720p30_low_when_only_software_encoder_exists() {
        let adapters = vec![ProbedAdapter {
            index: 0,
            name: "Microsoft Basic Render Driver".into(),
            driver: None,
            dedicated_mb: 0,
            software: true,
            hardware_encoder: None,
            supported_codecs: Vec::new(),
            displays: vec![display(1920, 1080, 60, true)],
        }];

        let rec = recommend(&adapters);
        assert!(!rec.hardware);
        assert_eq!(rec.encoder, "libx264");
        assert_eq!((rec.width, rec.height, rec.fps), (1280, 720, 30));
        assert_eq!(rec.quality, Quality::Low);
    }
}
