//! D3D11 device and BGRA → NV12 conversion with `ID3D11VideoProcessor`, from
//! phase 0 spike 2 (`tools/spike-wgc`).
//!
//! The converter renders straight into the encoder's surfaces: the frame
//! never leaves GPU memory. Output: BT.709, limited range (16–235), the
//! colour space the encoder signals.

use std::mem::ManuallyDrop;

use thiserror::Error;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_TEX2D_ARRAY_VPOV, D3D11_TEX2D_VPIV, D3D11_VIDEO_COLOR, D3D11_VIDEO_COLOR_0,
    D3D11_VIDEO_COLOR_RGBA, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2DARRAY, D3D11CreateDevice, ID3D11Device, ID3D11Texture2D,
    ID3D11VideoContext, ID3D11VideoContext1, ID3D11VideoDevice, ID3D11VideoProcessor,
    ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020, DXGI_RATIONAL,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::core::Interface;

#[derive(Debug, Error)]
pub enum GpuError {
    #[error("no graphics adapter at index {0}: check the `adapter` setting")]
    NoAdapter(u32),
    #[error("GPU operation failed: {0} (updating the graphics driver may help)")]
    Windows(#[from] windows::core::Error),
    #[error("cannot write {path}: {source}")]
    Write {
        path: std::path::PathBuf,
        source: std::io::Error,
    },
    #[error("cannot decode {path}: {source}")]
    Decode {
        path: std::path::PathBuf,
        source: windows::core::Error,
    },
    #[error("{0} has no video frame")]
    NoFrame(std::path::PathBuf),
}

/// A D3D11 device on the adapter at `adapter` (DXGI enumeration order), with
/// the video support NV12 surfaces and the video processor need. Capture,
/// conversion and encoding share it (ADR-0012: the GPU that renders the game).
pub fn create_device(adapter: u32) -> Result<ID3D11Device, GpuError> {
    // SAFETY: plain DXGI factory creation and adapter enumeration.
    let adapter_ref = unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        factory
            .EnumAdapters1(adapter)
            .map_err(|_| GpuError::NoAdapter(adapter))?
    };
    let mut device = None;
    // SAFETY: the adapter is valid; the out-pointer lives for the call.
    unsafe {
        D3D11CreateDevice(
            &adapter_ref,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    // A successful D3D11CreateDevice with a device out-pointer sets it.
    device.ok_or_else(|| windows::core::Error::empty().into())
}

/// Input → output color space conversion mode for [`Nv12Converter`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorMode {
    /// SDR BGRA (`B8G8R8A8_UNORM`, full range) → NV12 (BT.709, limited range).
    #[default]
    SdrToNv12,
    /// HDR scRGB (`R16G16B16A16_FLOAT`, linear FP16) → P010 (BT.2020 PQ,
    /// limited range) (CAP-06).
    HdrToP010,
    /// HDR P010 (BT.2020 PQ, limited range) → P010 (BT.2020 PQ, limited range)
    /// passthrough for HDR re-encoding (LIB-10).
    HdrP010ToP010,
    /// HDR P010 (BT.2020 PQ, limited range) → SDR NV12 (BT.709, limited range)
    /// hardware tone-mapping (CAP-07).
    HdrP010ToSdrNv12,
    /// HDR scRGB (`R16G16B16A16_FLOAT`, linear FP16) → SDR NV12 (BT.709,
    /// limited range) hardware tone-mapping (CAP-07).
    HdrFp16ToSdrNv12,
}

/// BGRA/FP16/P010 → NV12/P010 GPU colour converter, scaled to the output size
/// with aspect-ratio-preserving letterboxing (CAP-13). Views are cached per
/// texture: no allocation once the encoder's surface pool and the input
/// texture are stable.
pub struct Nv12Converter {
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    vp_enum: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
    /// Input view of the last input texture, keyed by its pointer. The view
    /// holds a reference to the texture, so the pointer cannot be reused
    /// while cached.
    input: Option<(usize, ID3D11VideoProcessorInputView)>,
    /// The output size, to fit each new input into (CAP-13).
    size: (u32, u32),
    /// Output views, keyed by texture pointer and array slice (same reasoning).
    /// Linear scan over a small Vec (encoder surface pools are typically 4–16
    /// textures) avoids HashMap hashing and COM AddRef/Release per frame.
    outputs: Vec<((usize, u32), ID3D11VideoProcessorOutputView)>,
}

impl Nv12Converter {
    /// A converter producing `width` × `height` SDR NV12 frames at `fps` (a
    /// hint for the driver) on `device`, which must have video support.
    pub fn new(device: &ID3D11Device, width: u32, height: u32, fps: u32) -> Result<Self, GpuError> {
        Self::new_with_mode(device, width, height, fps, ColorMode::SdrToNv12)
    }

    /// A converter configured for `mode` (SDR, 10-bit HDR P010, or HDR → SDR
    /// tone-mapping) producing `width` × `height` frames at `fps` on `device`.
    pub fn new_with_mode(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        fps: u32,
        mode: ColorMode,
    ) -> Result<Self, GpuError> {
        let video_device: ID3D11VideoDevice = device.cast()?;
        // SAFETY: plain getter on a valid device.
        let video_context: ID3D11VideoContext = unsafe { device.GetImmediateContext()? }.cast()?;
        let rate = DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            // The input size is only a hint: captured windows change size.
            InputWidth: width,
            InputHeight: height,
            OutputFrameRate: rate,
            OutputWidth: width,
            OutputHeight: height,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        // SAFETY: valid descriptor; the processor and its enumerator belong to
        // the same device and live as long as the converter.
        let (vp_enum, vp) = unsafe {
            let vp_enum = video_device.CreateVideoProcessorEnumerator(&content)?;
            let vp = video_device.CreateVideoProcessor(&vp_enum, 0)?;
            match mode {
                ColorMode::SdrToNv12 => {
                    // Bitfield: Usage (bit 0), RGB_Range (bit 1, 0 = full),
                    // YCbCr_Matrix (bit 2, 1 = BT.709), YCbCr_xvYCC (bit 3),
                    // Nominal_Range (bits 4-5, 1 = 16-235).
                    let input = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
                    let output = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                        _bitfield: (1 << 2) | (1 << 4),
                    };
                    video_context.VideoProcessorSetStreamColorSpace(&vp, 0, &input);
                    video_context.VideoProcessorSetOutputColorSpace(&vp, &output);
                }
                ColorMode::HdrToP010
                | ColorMode::HdrP010ToP010
                | ColorMode::HdrP010ToSdrNv12
                | ColorMode::HdrFp16ToSdrNv12 => {
                    let vc1: ID3D11VideoContext1 = video_context.cast()?;
                    let (in_cs, out_cs) = match mode {
                        ColorMode::HdrToP010 => (
                            DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709,
                            DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020,
                        ),
                        ColorMode::HdrP010ToP010 => (
                            DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020,
                            DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020,
                        ),
                        ColorMode::HdrP010ToSdrNv12 => (
                            DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020,
                            DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                        ),
                        ColorMode::HdrFp16ToSdrNv12 => (
                            DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709,
                            DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                        ),
                        ColorMode::SdrToNv12 => unreachable!(),
                    };
                    vc1.VideoProcessorSetStreamColorSpace1(&vp, 0, in_cs);
                    vc1.VideoProcessorSetOutputColorSpace1(&vp, out_cs);
                }
            }
            // Black bars where the input's aspect ratio leaves room (CAP-13).
            let black = D3D11_VIDEO_COLOR {
                Anonymous: D3D11_VIDEO_COLOR_0 {
                    RGBA: D3D11_VIDEO_COLOR_RGBA {
                        R: 0.0,
                        G: 0.0,
                        B: 0.0,
                        A: 1.0,
                    },
                },
            };
            video_context.VideoProcessorSetOutputBackgroundColor(&vp, false, &black);
            // No denoising, edge enhancement and the like.
            video_context.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            (vp_enum, vp)
        };
        Ok(Self {
            video_device,
            video_context,
            vp_enum,
            vp,
            input: None,
            size: (width, height),
            outputs: Vec::new(),
        })
    }

    /// Converts the whole of `input` (BGRA, render-target or shader-resource
    /// bindable) into slice `slice` of `output` (NV12, render-target bindable,
    /// the converter's size), scaled to fit with its aspect ratio kept: black
    /// bars fill the rest (CAP-13). Uses the
    /// device's immediate context: call it from the thread that owns it.
    pub fn convert(
        &mut self,
        input: &ID3D11Texture2D,
        output: &ID3D11Texture2D,
        slice: u32,
    ) -> Result<(), GpuError> {
        let input_key = input.as_raw() as usize;
        let input_view = match &self.input {
            Some((key, view)) if *key == input_key => view.clone(),
            _ => {
                let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: 0,
                        },
                    },
                };
                let mut view = None;
                // SAFETY: valid texture, enumerator and descriptor; valid out-pointer.
                unsafe {
                    self.video_device.CreateVideoProcessorInputView(
                        input,
                        &self.vp_enum,
                        &desc,
                        Some(&mut view),
                    )?
                };
                let view = view.ok_or_else(windows::core::Error::empty)?;
                // A new texture, maybe a new size: fit it again. Cached with
                // the view, so no per-frame GetDesc.
                let mut source = Default::default();
                // SAFETY: plain getters and setters on valid objects; `rect`
                // lives for the call.
                unsafe {
                    input.GetDesc(&mut source);
                    let rect = fit((source.Width, source.Height), self.size);
                    self.video_context.VideoProcessorSetStreamDestRect(
                        &self.vp,
                        0,
                        true,
                        Some(&rect),
                    );
                }
                self.input = Some((input_key, view.clone()));
                view
            }
        };

        let output_key = (output.as_raw() as usize, slice);
        let output_idx = match self.outputs.iter().position(|(k, _)| *k == output_key) {
            Some(idx) => idx,
            None => {
                // Array view: FFmpeg's pool textures may be arrays.
                let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
                    Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                        Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                            MipSlice: 0,
                            FirstArraySlice: slice,
                            ArraySize: 1,
                        },
                    },
                };
                let mut view = None;
                // SAFETY: valid texture, enumerator and descriptor; valid out-pointer.
                unsafe {
                    self.video_device.CreateVideoProcessorOutputView(
                        output,
                        &self.vp_enum,
                        &desc,
                        Some(&mut view),
                    )?
                };
                let view = view.ok_or_else(windows::core::Error::empty)?;
                self.outputs.push((output_key, view));
                self.outputs.len() - 1
            }
        };
        let output_view = &self.outputs[output_idx].1;

        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(input_view)),
            ..Default::default()
        };
        // SAFETY: the views and the processor belong to the same device.
        let blt = unsafe {
            self.video_context.VideoProcessorBlt(
                &self.vp,
                output_view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        // SAFETY: releases the reference moved into the stream descriptor,
        // which is not used afterwards.
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        Ok(blt?)
    }
}

/// The largest rectangle of `source`'s aspect ratio centred in `target`, on
/// even coordinates so NV12's 2 × 2 chroma blocks never straddle a bar.
fn fit((sw, sh): (u32, u32), (tw, th): (u32, u32)) -> RECT {
    let (sw, sh, tw, th) = (
        u64::from(sw.max(1)),
        u64::from(sh.max(1)),
        u64::from(tw),
        u64::from(th),
    );
    // Compare sw/sh with tw/th without division: the wider side is bounded.
    let (w, h) = if sw * th > tw * sh {
        (tw, tw * sh / sw)
    } else {
        (th * sw / sh, th)
    };
    let even = |v: u64| (v & !1) as i32;
    let (left, top) = (even((tw - w) / 2), even((th - h) / 2));
    // Values fit in i32: they never exceed the target size, a u32 texture size
    // capped by D3D11 at 16384.
    RECT {
        left,
        top,
        right: tw as i32 - left,
        bottom: th as i32 - top,
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
        D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC,
    };

    use super::*;

    fn texture(
        device: &ID3D11Device,
        format: DXGI_FORMAT,
        (width, height): (u32, u32),
        staging: bool,
        bgra: Option<&[[u8; 4]]>,
    ) -> ID3D11Texture2D {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if staging {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: if staging {
                0
            } else {
                (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32
            },
            CPUAccessFlags: if staging {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: 0,
        };
        let data = bgra.map(|pixels| D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        });
        let mut texture = None;
        // SAFETY: valid descriptor; `data` covers width × height BGRA pixels.
        unsafe {
            device
                .CreateTexture2D(
                    &desc,
                    data.as_ref().map(std::ptr::from_ref),
                    Some(&mut texture),
                )
                .unwrap()
        };
        texture.unwrap()
    }

    /// Reads an NV12 texture back: the Y plane, then the UV plane.
    fn read_nv12(
        device: &ID3D11Device,
        nv12: &ID3D11Texture2D,
        (w, h): (u32, u32),
    ) -> (Vec<u8>, Vec<u8>) {
        let staging = texture(device, DXGI_FORMAT_NV12, (w, h), true, None);
        // SAFETY: test-only readback of a texture we created; the mapped
        // memory holds `h` luma rows then `h / 2` chroma rows of RowPitch bytes.
        unsafe {
            let context = device.GetImmediateContext().unwrap();
            context.CopyResource(&staging, nv12);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .unwrap();
            let pitch = map.RowPitch as usize;
            let bytes =
                std::slice::from_raw_parts(map.pData.cast::<u8>(), pitch * h as usize * 3 / 2);
            let rows = |from: usize, count: usize| -> Vec<u8> {
                (from..from + count)
                    .flat_map(|r| bytes[r * pitch..r * pitch + w as usize].iter().copied())
                    .collect()
            };
            let planes = (rows(0, h as usize), rows(h as usize, h as usize / 2));
            context.Unmap(&staging, 0);
            planes
        }
    }

    /// Converts a solid BGRA colour from `from` to `to` and checks the
    /// averaged Y, U and V against BT.709 limited range.
    fn check(from: (u32, u32), to: (u32, u32), bgra: [u8; 4], yuv: [u8; 3]) {
        // WARP (the software device) has no video processor: a real GPU is needed.
        let device = create_device(0).unwrap();
        let pixels = vec![bgra; (from.0 * from.1) as usize];
        let input = texture(
            &device,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            from,
            false,
            Some(&pixels),
        );
        let output = texture(&device, DXGI_FORMAT_NV12, to, false, None);
        let mut converter = Nv12Converter::new(&device, to.0, to.1, 60).unwrap();
        converter.convert(&input, &output, 0).unwrap();
        // Twice: the second call goes through the cached views.
        converter.convert(&input, &output, 0).unwrap();
        assert_eq!(converter.outputs.len(), 1);

        let (luma, chroma) = read_nv12(&device, &output, to);
        let near = |value: u8, want: u8| value.abs_diff(want) <= 2;
        assert!(
            luma.iter().all(|&y| near(y, yuv[0])),
            "Y {:?}, want {}",
            &luma[..4],
            yuv[0]
        );
        for uv in chroma.as_chunks::<2>().0 {
            assert!(
                near(uv[0], yuv[1]) && near(uv[1], yuv[2]),
                "UV {uv:?}, want {yuv:?}"
            );
        }
    }

    #[test]
    #[ignore = "needs a GPU with a video processor"]
    fn converts_to_bt709_limited_range() {
        check((64, 36), (64, 36), [255, 255, 255, 255], [235, 128, 128]);
        check((64, 36), (64, 36), [0, 0, 0, 255], [16, 128, 128]);
        // Pure red (BGRA order): Y 63, Cb 102, Cr 240.
        check((64, 36), (64, 36), [0, 0, 255, 255], [63, 102, 240]);
    }

    #[test]
    #[ignore = "needs a GPU with a video processor"]
    fn scales_to_the_output_size() {
        check((128, 72), (64, 36), [0, 0, 255, 255], [63, 102, 240]);
        check((32, 18), (64, 36), [0, 0, 255, 255], [63, 102, 240]);
    }

    #[test]
    #[ignore = "needs a GPU with a video processor"]
    fn letterboxes_another_aspect_ratio() {
        // A 4:3 red frame in 16:9: black pillars of (64 - 48) / 2 = 8 columns.
        let device = create_device(0).unwrap();
        let red = vec![[0, 0, 255, 255]; 48 * 36];
        let input = texture(
            &device,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            (48, 36),
            false,
            Some(&red),
        );
        let output = texture(&device, DXGI_FORMAT_NV12, (64, 36), false, None);
        let mut converter = Nv12Converter::new(&device, 64, 36, 60).unwrap();
        converter.convert(&input, &output, 0).unwrap();
        let (luma, _) = read_nv12(&device, &output, (64, 36));
        let row = &luma[18 * 64..19 * 64];
        assert!(row[..6].iter().all(|y| y.abs_diff(16) <= 2), "{row:?}");
        assert!(row[10..54].iter().all(|y| y.abs_diff(63) <= 2), "{row:?}");
        assert!(row[58..].iter().all(|y| y.abs_diff(16) <= 2), "{row:?}");
    }

    #[test]
    fn fits_keeping_the_aspect_ratio() {
        let rect = |r: RECT| (r.left, r.top, r.right, r.bottom);
        // Same ratio: the whole frame.
        assert_eq!(rect(fit((3840, 2160), (1920, 1080))), (0, 0, 1920, 1080));
        // 4:3 into 16:9: pillarbox.
        assert_eq!(rect(fit((1440, 1080), (1920, 1080))), (240, 0, 1680, 1080));
        // 64:27 into 16:9: letterbox, 1920 × 810, top 135 rounded to 134.
        assert_eq!(rect(fit((2560, 1080), (1920, 1080))), (0, 134, 1920, 946));
        // A minimized 0 × 0 window does not divide by zero.
        let _ = fit((0, 0), (1920, 1080));
    }

    #[test]
    fn rejects_a_missing_adapter() {
        assert!(matches!(
            create_device(u32::MAX),
            Err(GpuError::NoAdapter(u32::MAX))
        ));
    }
}
