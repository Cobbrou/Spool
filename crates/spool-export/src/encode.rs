//! The export itself, on Windows: Media Foundation decodes, the capture's
//! encoder re-encodes, FFmpeg muxes.

use std::fs;
use std::path::Path;
use std::time::Duration;

use spool_buffer::Packet;
use spool_encode::ffmpeg::{
    ColorPipeline, EncodedPacket, RateControl, Settings, VideoCodec, VideoEncoder,
};
use spool_gpu::d3d11::create_device;
use spool_gpu::decode::{FrameReader, VideoInfo};
use spool_mux::mp4::{Track, read_audio, write};
use tracing::info;

use crate::{
    CompressOptions, CompressOutcome, ExportError, PASSES, compression_bitrate, corrected,
    frame_size, video_bitrate,
};

/// Writes `clip` re-encoded to at most `max_bytes` into a new MP4 at `out`,
/// atomically, on the GPU at `adapter` (DXGI enumeration order). Returns
/// its length. `clip` is left as it is.
pub fn export(
    clip: &Path,
    out: &Path,
    max_bytes: u64,
    adapter: u32,
) -> Result<Duration, ExportError> {
    let io = |path: &Path| {
        let path = path.to_owned();
        move |source| ExportError::Io { path, source }
    };
    let (audio, length) = read_audio(clip)?;
    let audio_bytes: u64 = audio
        .iter()
        .flat_map(|s| &s.packets)
        .map(|p| p.data.len() as u64)
        .sum();
    let source_bytes = fs::metadata(clip).map_err(io(clip))?.len();
    let mut bitrate = video_bitrate(max_bytes, length, audio_bytes, source_bytes)?;
    let device = create_device(adapter)?;
    for pass in 1..=PASSES {
        let (encoder, video) = encode(&device, clip, bitrate)?;
        let video_bytes: u64 = video.iter().map(|p| p.data.len() as u64).sum();
        let payload_bytes = video_bytes.saturating_add(audio_bytes);
        // MP4 container overhead is always positive: if raw packet payloads
        // already exceed `max_bytes`, skip the `+faststart` + `fsync` write.
        if payload_bytes > max_bytes {
            if pass < PASSES {
                info!(
                    pass,
                    bitrate,
                    payload_bytes,
                    max_bytes,
                    "export payload exceeds limit, skipping mux and encoding again"
                );
                bitrate = corrected(bitrate, max_bytes, payload_bytes, audio_bytes);
                continue;
            }
            break;
        }
        let mut tracks = vec![Track {
            parameters: encoder.parameters(),
            time_base: encoder.time_base(),
            packets: &video,
            origin: 0,
        }];
        tracks.extend(audio.iter().map(|s| Track {
            parameters: &s.parameters,
            time_base: s.time_base,
            packets: &s.packets,
            origin: 0,
        }));
        write(out, &tracks)?;
        let written = fs::metadata(out).map_err(io(out))?.len();
        if written <= max_bytes {
            info!(pass, bitrate, written, "exported {}", out.display());
            return Ok(length);
        }
        info!(
            pass,
            bitrate, written, max_bytes, "export too large, encoding again"
        );
        bitrate = corrected(bitrate, max_bytes, written, audio_bytes);
    }
    let _ = fs::remove_file(out);
    Err(ExportError::Oversized {
        max_mb: max_bytes / 1_000_000,
    })
}

/// Re-encodes `clip` in place to HEVC or AV1 on the GPU (LIB-10), keeping its
/// resolution, frame rate, HDR color space (when 10-bit P010 is available) and
/// all audio tracks intact.
///
/// The compressed clip is written to a sibling temporary file, `fsync`ed,
/// verified to be strictly smaller than the original, and atomically renamed
/// over `clip`. If the target hardware codec is unavailable, the output is not
/// smaller, or replacing fails (e.g. `clip` is open in a player), the original
/// file is left untouched.
pub fn compress(clip: &Path, options: CompressOptions) -> Result<CompressOutcome, ExportError> {
    let io = |path: &Path| {
        let path = path.to_owned();
        move |source| ExportError::Io { path, source }
    };
    let (audio, length) = read_audio(clip)?;
    let audio_bytes: u64 = audio
        .iter()
        .flat_map(|s| &s.packets)
        .map(|p| p.data.len() as u64)
        .sum();
    let source_bytes = fs::metadata(clip).map_err(io(clip))?.len();
    let device = create_device(options.adapter)?;
    let mut reader = FrameReader::open(&device, clip, |info| (info.width, info.height))?;
    let info = reader.info();
    let (num, den) = info.frame_rate;
    let fps = ((num + den / 2) / den.max(1)).max(1);
    let bitrate = compression_bitrate(
        info.width,
        info.height,
        fps,
        options.codec,
        options.quality,
        source_bytes,
        audio_bytes,
        length,
    );
    let p010_hdr = info.hdr && reader.is_p010();
    let target_codec = options.codec.to_video_codec();
    let settings = Settings {
        width: info.width,
        height: info.height,
        fps,
        codec: target_codec,
        rate: RateControl::Vbr(bitrate),
        color: if p010_hdr {
            ColorPipeline::HdrP010
        } else {
            ColorPipeline::Sdr
        },
    };
    let mut encoder = VideoEncoder::new(&device, &settings)?;
    if encoder.codec() != target_codec {
        return Err(ExportError::CodecUnavailable(target_codec));
    }

    let mut video = Vec::new();
    let mut keep = |p: EncodedPacket<'_>| {
        video.push(Packet {
            pts: p.pts,
            dts: p.dts,
            duration: p.duration,
            keyframe: p.keyframe,
            data: p.data.into(),
        });
    };
    let fps_f = f64::from(fps);
    let mut last = -1;
    while let Some((at, frame)) = reader.next_frame()? {
        let pts = ((at.as_secs_f64() * fps_f).round() as i64).max(last + 1);
        last = pts;
        encoder.encode(frame, pts, &mut keep)?;
    }
    encoder.flush(&mut keep)?;
    // Release the Media Foundation reader handle on `clip` before replacing it.
    drop(reader);

    if video.is_empty() {
        return Err(ExportError::EmptyVideo);
    }
    let video_bytes: u64 = video.iter().map(|p| p.data.len() as u64).sum();
    let payload_bytes = video_bytes.saturating_add(audio_bytes);
    if payload_bytes >= source_bytes {
        return Ok(CompressOutcome::NotSmaller {
            old_bytes: source_bytes,
            new_bytes: payload_bytes,
        });
    }

    let mut temp_os = clip.as_os_str().to_owned();
    temp_os.push(".spool-compress.mp4");
    let temp = std::path::PathBuf::from(temp_os);

    let mut tracks = vec![Track {
        parameters: encoder.parameters(),
        time_base: encoder.time_base(),
        packets: &video,
        origin: 0,
    }];
    tracks.extend(audio.iter().map(|s| Track {
        parameters: &s.parameters,
        time_base: s.time_base,
        packets: &s.packets,
        origin: 0,
    }));
    write(&temp, &tracks)?;

    let new_bytes = match fs::metadata(&temp) {
        Ok(meta) => meta.len(),
        Err(source) => {
            let _ = fs::remove_file(&temp);
            return Err(ExportError::Io { path: temp, source });
        }
    };
    if new_bytes >= source_bytes {
        let _ = fs::remove_file(&temp);
        return Ok(CompressOutcome::NotSmaller {
            old_bytes: source_bytes,
            new_bytes,
        });
    }

    if let Err(source) = fs::rename(&temp, clip) {
        let _ = fs::remove_file(&temp);
        return Err(ExportError::Io {
            path: clip.to_owned(),
            source,
        });
    }

    let actual_codec = encoder.codec();
    let hdr = encoder.is_hdr();
    info!(
        codec = actual_codec.as_str(),
        old_bytes = source_bytes,
        new_bytes,
        hdr,
        "compressed {}",
        clip.display()
    );
    Ok(CompressOutcome::Compressed {
        old_bytes: source_bytes,
        new_bytes,
        codec: actual_codec,
        hdr,
    })
}

/// The encoder settings for the video `info` at `bitrate`.
fn settings(info: VideoInfo, bitrate: i64, p010_hdr: bool) -> Settings {
    let (num, den) = info.frame_rate;
    let fps = ((num + den / 2) / den.max(1)).max(1);
    let (width, height) = frame_size(info.width, info.height, fps, bitrate);
    Settings {
        width,
        height,
        fps,
        codec: VideoCodec::H264,
        rate: RateControl::Vbr(bitrate),
        // CAP-07: tone-map decoded 10-bit P010 HDR clips to SDR BT.709 so
        // exported clips look accurate on SDR players and chat apps.
        color: if p010_hdr {
            ColorPipeline::ToneMapP010ToSdr
        } else {
            ColorPipeline::Sdr
        },
    }
}

/// Every frame of `clip` encoded at `bitrate`: the encoder, for its stream
/// parameters, and the packets, in decoding order.
fn encode(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    clip: &Path,
    bitrate: i64,
) -> Result<(VideoEncoder, Vec<Packet>), ExportError> {
    let mut reader = FrameReader::open(device, clip, |info| {
        let s = settings(info, bitrate, false);
        (s.width, s.height)
    })?;
    let p010_hdr = reader.info().hdr && reader.is_p010();
    if p010_hdr {
        info!("export: tone-mapping HDR clip to SDR BT.709 (CAP-07)");
    }
    let settings = settings(reader.info(), bitrate, p010_hdr);
    let mut encoder = VideoEncoder::new(device, &settings)?;
    let mut packets = Vec::new();
    let mut keep = |p: EncodedPacket<'_>| {
        packets.push(Packet {
            pts: p.pts,
            dts: p.dts,
            duration: p.duration,
            keyframe: p.keyframe,
            data: p.data.into(),
        });
    };
    let fps = f64::from(settings.fps);
    let mut last = -1;
    while let Some((at, frame)) = reader.next_frame()? {
        // Spool's clips are constant frame rate: one tick per frame.
        let pts = ((at.as_secs_f64() * fps).round() as i64).max(last + 1);
        last = pts;
        encoder.encode(frame, pts, &mut keep)?;
    }
    encoder.flush(&mut keep)?;
    Ok((encoder, packets))
}

#[cfg(test)]
mod tests {
    use spool_audio::synthetic::{Beeps, CHANNELS, SAMPLE_RATE};
    use spool_encode::aac::AacEncoder;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    use super::*;

    const SECONDS: u32 = 4;
    const FPS: u32 = 30;
    const SIZE: (u32, u32) = (640, 360);

    /// A 4 s clip of noise, which no encoder can shrink, and beeps.
    fn noisy_clip(path: &Path) {
        let device = create_device(0).unwrap();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: SIZE.0,
            Height: SIZE.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        // SAFETY: valid descriptor and out-pointer.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }.unwrap();
        let texture = texture.unwrap();
        // SAFETY: plain call on a live device.
        let context = unsafe { device.GetImmediateContext() }.unwrap();
        let settings = Settings {
            width: SIZE.0,
            height: SIZE.1,
            fps: FPS,
            codec: VideoCodec::H264,
            rate: RateControl::Vbr(8_000_000),
            color: ColorPipeline::Sdr,
        };
        let mut encoder = VideoEncoder::new(&device, &settings).unwrap();
        let mut video = Vec::new();
        let mut keep = |p: EncodedPacket<'_>| {
            video.push(Packet {
                pts: p.pts,
                dts: p.dts,
                duration: p.duration,
                keyframe: p.keyframe,
                data: p.data.into(),
            })
        };
        let mut pixels = vec![0u32; (SIZE.0 * SIZE.1) as usize];
        let mut seed = 0x2545_f491_u32;
        for pts in 0..i64::from(SECONDS * FPS) {
            for pixel in &mut pixels {
                // xorshift32
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                *pixel = seed | 0xff00_0000;
            }
            // SAFETY: `pixels` holds the texture's rows, SIZE.0 * 4 bytes each.
            unsafe {
                context.UpdateSubresource(&texture, 0, None, pixels.as_ptr().cast(), SIZE.0 * 4, 0)
            };
            encoder.encode(&texture, pts, &mut keep).unwrap();
        }
        encoder.flush(&mut keep).unwrap();

        let mut aac = AacEncoder::new(160_000).unwrap();
        let mut beeps = Beeps::new();
        let mut samples = vec![[0.0; CHANNELS]; 1000];
        let mut sound = Vec::new();
        while beeps.fill(&mut samples) < i64::from(SAMPLE_RATE * SECONDS) {
            aac.encode(&samples, &mut |p| {
                sound.push(Packet {
                    pts: p.pts,
                    dts: p.dts,
                    duration: p.duration,
                    keyframe: p.keyframe,
                    data: p.data.into(),
                })
            })
            .unwrap();
        }
        let tracks = [
            Track {
                parameters: encoder.parameters(),
                time_base: encoder.time_base(),
                packets: &video,
                origin: 0,
            },
            Track {
                parameters: aac.parameters(),
                time_base: aac.time_base(),
                packets: &sound,
                origin: 0,
            },
        ];
        write(path, &tracks).unwrap();
    }

    #[test]
    #[ignore = "needs a GPU with a hardware decoder and FFmpeg's DLLs"]
    fn fits_a_clip_into_the_size() {
        let dir = std::env::temp_dir().join(format!("spool-export-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (clip, out) = (dir.join("clip.mp4"), dir.join("clip_discord.mp4"));
        noisy_clip(&clip);
        let source = fs::metadata(&clip).unwrap().len();
        let max = 1_000_000;
        assert!(source > 2 * max, "source {source} bytes");

        let length = export(&clip, &out, max, 0).unwrap();
        assert_eq!(length, Duration::from_secs(SECONDS.into()));
        let written = fs::metadata(&out).unwrap().len();
        assert!(written <= max, "{written} bytes");
        assert!(written > max / 2, "{written} bytes: the size is wasted");
        assert_eq!(fs::metadata(&clip).unwrap().len(), source, "clip untouched");
        let (audio, exported) = read_audio(&out).unwrap();
        let (sound, _) = read_audio(&clip).unwrap();
        assert_eq!(audio[0].packets.len(), sound[0].packets.len());
        let off = exported.abs_diff(length);
        assert!(off < Duration::from_millis(50), "{exported:?}");

        // Too small for 4 s: refused before encoding.
        assert!(matches!(
            export(&clip, &dir.join("tiny.mp4"), 50_000, 0),
            Err(ExportError::TooLong { .. })
        ));
        fs::remove_dir_all(&dir).unwrap();
    }
}
