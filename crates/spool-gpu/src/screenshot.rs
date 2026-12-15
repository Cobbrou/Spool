//! Screenshots (LIB-09): a captured frame read back to the CPU, then written
//! as a PNG by the Windows Imaging Component
//! ([ADR-0017](../../docs/adr/0017-screenshots.md)).
//!
//! The only GPU → CPU copy of a captured frame in Spool: one per screenshot,
//! asked for by the user, never per frame (`docs/performance.md`).

use std::fs::{self, OpenOptions};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Device, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R16G16B16A16_FLOAT};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
    GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGR, IWICImagingFactory,
    WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::StructuredStorage::IPropertyBag2;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::{GUID, HSTRING, Interface};

use crate::d3d11::GpuError;
use crate::tonemap::scrgb_fp16_to_srgb_bgra;

/// A frame on the CPU: BGRA rows of `width` pixels, without padding.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// A frame copied, on the GPU, into a texture the CPU can read: what the
/// thread that owns the frame hands to another, which reads it with
/// [`Snapshot::read`] while the first goes on.
pub struct Snapshot {
    device: ID3D11Device,
    staging: ID3D11Texture2D,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
}

// SAFETY: a D3D11 device and its resources are free-threaded; the immediate
// context that `read` uses is made safe to share by [`snapshot`]
// (SetMultithreadProtected).
unsafe impl Send for Snapshot {}

/// Copies `texture` (BGRA, on `device`) into a new staging texture. Queues
/// the copy and returns: under a millisecond for the caller.
pub fn snapshot(device: &ID3D11Device, texture: &ID3D11Texture2D) -> Result<Snapshot, GpuError> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: valid texture and out-pointer.
    unsafe { texture.GetDesc(&mut desc) };
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        ..desc
    };
    let mut staging = None;
    // SAFETY: valid descriptor and out-pointer; the multithread flag is a
    // plain switch, already on when the encoder opened the device.
    unsafe {
        let _ = device
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true);
        device.CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
    }
    let staging = staging.ok_or_else(windows::core::Error::empty)?;
    // SAFETY: same size and format, both on `device`. Flush submits the copy
    // so `Snapshot::read` (which maps with DO_NOT_WAIT) cannot stall if the
    // capture thread pauses or exits right after.
    unsafe {
        let context = device.GetImmediateContext()?;
        context.CopyResource(&staging, texture);
        context.Flush();
    };
    Ok(Snapshot {
        device: device.clone(),
        staging,
        format: desc.Format,
        width: desc.Width,
        height: desc.Height,
    })
}

impl Snapshot {
    /// Waits for the copy and reads it. Polls rather than blocking in Map,
    /// which would hold the context's lock, and so the encoder, meanwhile.
    pub fn read(self) -> Result<Image, GpuError> {
        // SAFETY: the device is alive; its context is multithread protected.
        let context = unsafe { self.device.GetImmediateContext()? };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            // SAFETY: a staging texture of `device`, readable by the CPU.
            let map = unsafe {
                context.Map(
                    &self.staging,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
            };
            match map {
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(1));
                }
                result => break result?,
            }
        }
        let (width, height) = (self.width as usize, self.height as usize);
        let pitch = mapped.RowPitch as usize;
        let bgra = if self.format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            // SAFETY: Map succeeded: `height` rows of `pitch` bytes holding
            // R16G16B16A16_FLOAT pixels, readable until Unmap.
            let raw =
                unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * height) };
            scrgb_fp16_to_srgb_bgra(raw, width, height, pitch)
        } else {
            let row = width * 4;
            let mut bgra = Vec::with_capacity(row * height);
            for y in 0..height {
                // SAFETY: Map succeeded: `height` rows of `RowPitch` bytes, each
                // starting with `width` BGRA pixels, readable until Unmap.
                let line = unsafe {
                    std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * pitch), row)
                };
                bgra.extend_from_slice(line);
            }
            bgra
        };
        // SAFETY: mapped above; nothing borrows the mapping any more.
        unsafe { context.Unmap(&self.staging, 0) };
        Ok(Image {
            width: self.width,
            height: self.height,
            bgra,
        })
    }
}

impl Image {
    /// Writes the image to `path` as a PNG, without its alpha channel (a
    /// window capture has none worth keeping), atomically: a `.part` file,
    /// flushed to disk, then renamed.
    pub fn save_png(&self, path: &Path) -> Result<(), GpuError> {
        self.save(path, &GUID_ContainerFormatPng)
    }

    /// Writes the image to `path` as a JPEG (WIC's default quality, 0.9),
    /// atomically like [`Image::save_png`]: thumbnails (LIB-03).
    pub fn save_jpeg(&self, path: &Path) -> Result<(), GpuError> {
        self.save(path, &GUID_ContainerFormatJpeg)
    }

    fn save(&self, path: &Path, container: &GUID) -> Result<(), GpuError> {
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        // SAFETY: COM on this thread, released below if this call took it.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let written = self
            .encode(Path::new(&part), container)
            .map_err(|e| GpuError::Write {
                path: path.to_owned(),
                source: std::io::Error::other(e),
            });
        if com.is_ok() {
            // SAFETY: balances the successful CoInitializeEx above, once
            // every COM object of `encode` is released.
            unsafe { CoUninitialize() };
        }
        let synced = written.and_then(|()| {
            OpenOptions::new()
                .write(true)
                .open(&part)
                .and_then(|file| file.sync_all())
                .and_then(|()| fs::rename(&part, path))
                .map_err(|source| GpuError::Write {
                    path: path.to_owned(),
                    source,
                })
        });
        if synced.is_err() {
            let _ = fs::remove_file(&part);
        }
        synced
    }

    fn encode(&self, path: &Path, container: &GUID) -> windows::core::Result<()> {
        let stride = self.width * 4;
        // SAFETY: plain WIC calls; `self.bgra` holds `height` rows of
        // `stride` bytes and outlives the bitmap, which WIC copies from at
        // CreateBitmapFromMemory.
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bitmap = factory.CreateBitmapFromMemory(
                self.width,
                self.height,
                &GUID_WICPixelFormat32bppBGR,
                stride,
                &self.bgra,
            )?;
            let stream = factory.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
            let encoder = factory.CreateEncoder(container, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or_else(windows::core::Error::empty)?;
            frame.Initialize(None::<&IPropertyBag2>)?;
            frame.SetSize(self.width, self.height)?;
            // 24 bits: WriteSource drops the unused byte of each pixel.
            let mut format = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut format)?;
            frame.WriteSource(&bitmap, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA,
        D3D11_USAGE_DEFAULT,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Imaging::{WICDecodeMetadataCacheOnDemand, WICRect};

    use super::*;
    use crate::d3d11::create_device;

    /// A BGRA texture filled with `pixel`, as the capture hands them out.
    fn texture(device: &ID3D11Device, width: u32, height: u32, pixel: [u8; 4]) -> ID3D11Texture2D {
        let data: Vec<u8> = pixel
            .iter()
            .copied()
            .cycle()
            .take((width * height * 4) as usize)
            .collect();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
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
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: valid descriptor, `data` outlives the call.
        unsafe {
            device
                .CreateTexture2D(&desc, Some(&init), Some(&mut texture))
                .unwrap()
        };
        texture.unwrap()
    }

    /// Size and first pixel (BGR) of the PNG at `path`, decoded by WIC.
    fn decode(path: &Path) -> (u32, u32, [u8; 3]) {
        // SAFETY: plain WIC calls on a PNG this test wrote.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let decoder = factory
                .CreateDecoderFromFilename(
                    &HSTRING::from(path.as_os_str()),
                    None,
                    GENERIC_READ,
                    WICDecodeMetadataCacheOnDemand,
                )
                .unwrap();
            let frame = decoder.GetFrame(0).unwrap();
            assert_eq!(frame.GetPixelFormat().unwrap(), GUID_WICPixelFormat24bppBGR);
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height).unwrap();
            let mut pixel = [0u8; 3];
            let rect = WICRect {
                X: 0,
                Y: 0,
                Width: 1,
                Height: 1,
            };
            frame.CopyPixels(&rect, 3, &mut pixel).unwrap();
            (width, height, pixel)
        }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn saves_a_texture_as_png() {
        let device = create_device(0).unwrap();
        // An odd width: rows of the staging texture are padded.
        let texture = texture(&device, 101, 50, [10, 20, 30, 0]);
        let snapshot = snapshot(&device, &texture).unwrap();
        // Read on another thread, as spoold does.
        let image = std::thread::spawn(move || snapshot.read().unwrap())
            .join()
            .unwrap();
        assert_eq!(
            (image.width, image.height, image.bgra.len()),
            (101, 50, 101 * 50 * 4)
        );
        assert_eq!(image.bgra[..4], [10, 20, 30, 0]);

        let dir = std::env::temp_dir().join(format!("spool-png-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.png");
        image.save_png(&path).unwrap();
        // Alpha 0 dropped, not turned into a transparent image.
        assert_eq!(decode(&path), (101, 50, [10, 20, 30]));
        assert!(!dir.join("shot.png.part").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "a measurement: needs a GPU"]
    fn measures_a_4k_screenshot() {
        let device = create_device(0).unwrap();
        let dir = std::env::temp_dir().join(format!("spool-png-4k-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (width, height) in [(1920, 1080), (3840, 2160)] {
            let texture = texture(&device, width, height, [40, 80, 120, 255]);
            snapshot(&device, &texture).unwrap().read().unwrap();
            let start = Instant::now();
            let shot = snapshot(&device, &texture).unwrap();
            let copy = start.elapsed();
            let start = Instant::now();
            let image = shot.read().unwrap();
            let read = start.elapsed();
            let start = Instant::now();
            image.save_png(&dir.join("shot.png")).unwrap();
            println!(
                "{width}x{height}: snapshot {copy:?} (encode-video thread), then read {read:?} and PNG {:?} (caller)",
                start.elapsed()
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
