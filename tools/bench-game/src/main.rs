//! A stand-in game for capture benchmarks: a borderless window over the main
//! monitor, presented through a flip-model swap chain with tearing allowed, as
//! fast as it can, with a fixed CPU load (a busy loop) and GPU load (texture
//! copies) per frame. Each frame clears the window to a new colour, so a
//! capture sees new content every frame. It times its own frames: measuring
//! what capture costs a game needs neither the game nor PresentMon (which
//! needs administrator rights).
//!
//! Usage and results: tools/bench-game/README.md.

#[cfg(not(windows))]
fn main() {
    eprintln!("bench-game only runs on Windows");
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    imp::run()
}

#[cfg(windows)]
mod imp {
    use std::time::{Duration, Instant};

    use anyhow::{Context, Result, bail};
    use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device,
        ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
        DXGI_PRESENT_ALLOW_TEARING, DXGI_SCALING_NONE, DXGI_SWAP_CHAIN_DESC1,
        DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING, DXGI_SWAP_EFFECT_FLIP_DISCARD,
        DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter1, IDXGIFactory6, IDXGISwapChain1,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{
        GetCurrentProcessorNumber, GetCurrentThread, SetThreadAffinityMask,
    };
    use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetSystemMetrics, MSG, PM_REMOVE,
        PeekMessageW, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN, TranslateMessage, WNDCLASSEXW,
        WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    };
    use windows::core::w;

    /// Steps of CPU work per frame: about 6 ms on the phase 0 laptop, which
    /// makes the game CPU-bound at ~150 FPS like the phase 0 game scene.
    const CPU_WORK: u32 = 52_000;
    /// Size of the memory chain the CPU work walks, in KB: more than the
    /// caches, so the work is sensitive to memory contention like a game.
    const CHAIN_KB: usize = 64 << 10;

    /// Side of the two textures the GPU load copies into each other (RGBA8,
    /// 64 MB each).
    const GPU_TEXTURE: u32 = 4096;

    struct Args {
        seconds: f64,
        warmup: f64,
        cpu_work: u32,
        chain_kb: usize,
        gpu_copies: u32,
        adapter: Option<u32>,
        affinity: Option<usize>,
    }

    fn parse() -> Result<Args> {
        let mut args = Args {
            seconds: 20.0,
            warmup: 3.0,
            cpu_work: CPU_WORK,
            chain_kb: CHAIN_KB,
            gpu_copies: 4,
            adapter: None,
            affinity: None,
        };
        let mut it = std::env::args().skip(1);
        while let Some(flag) = it.next() {
            let value = it.next().with_context(|| format!("{flag} needs a value"))?;
            match flag.as_str() {
                "--seconds" => args.seconds = value.parse()?,
                "--warmup" => args.warmup = value.parse()?,
                "--cpu-work" => args.cpu_work = value.parse()?,
                "--chain-kb" => args.chain_kb = value.parse()?,
                "--gpu-copies" => args.gpu_copies = value.parse()?,
                "--adapter" => args.adapter = Some(value.parse()?),
                "--affinity" => {
                    args.affinity = Some(usize::from_str_radix(value.trim_start_matches("0x"), 16)?)
                }
                _ => bail!(
                    "unknown flag {flag}; flags: --seconds --warmup --cpu-work --chain-kb --gpu-copies --adapter --affinity (hex mask)"
                ),
            }
        }
        Ok(args)
    }

    pub fn run() -> Result<()> {
        let args = parse()?;
        if let Some(mask) = args.affinity {
            // SAFETY: pseudo-handle of this thread.
            if unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) } == 0 {
                bail!("cannot set the thread affinity to {mask:#x}");
            }
        }
        let hwnd = create_window()?;
        // SAFETY: plain factory creation and adapter enumeration.
        let (factory, adapter): (IDXGIFactory6, IDXGIAdapter1) = unsafe {
            let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let adapter = match args.adapter {
                Some(i) => factory.EnumAdapters1(i)?,
                None => {
                    factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)?
                }
            };
            (factory, adapter)
        };
        // SAFETY: valid adapter; plain getter.
        let name = unsafe { adapter.GetDesc1()? }.Description;
        let name = String::from_utf16_lossy(&name);
        let (device, context) = create_device(&adapter)?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 3,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32,
            ..Default::default()
        };
        // SAFETY: valid device, window and descriptor.
        let swap_chain: IDXGISwapChain1 =
            unsafe { factory.CreateSwapChainForHwnd(&device, hwnd, &desc, None, None)? };
        // With D3D11 flip-model swap chains, buffer 0 is always the current
        // back buffer: one view serves every frame.
        // SAFETY: valid swap chain and device; out-pointer lives for the call.
        let rtv = unsafe {
            let back: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            rtv.context("no render target view")?
        };
        let load = [gpu_texture(&device)?, gpu_texture(&device)?];

        let chain = chain(args.chain_kb << 8);
        let mut at = 0;
        let mut sum = 0u64;
        let warmup = Instant::now() + Duration::from_secs_f64(args.warmup);
        let mut end = None;
        // Per measured frame: interval between Present returns, CPU time from
        // the last Present return to this Present call, time inside Present.
        let capacity = (args.seconds * 2000.0) as usize;
        let (mut intervals, mut busy, mut presents) = (
            Vec::with_capacity(capacity),
            Vec::with_capacity(capacity),
            Vec::with_capacity(capacity),
        );
        let mut last = Instant::now();
        let mut frame: u64 = 0;
        // Frames by the logical processor their CPU work ended on.
        let mut cpus = [0u32; 64];
        // TSC ticks the CPU work took, and those the thread actually ran for.
        let (mut work_wall, mut work_run) = (0u64, 0u64);
        loop {
            pump();
            // The game's own work: logic on the CPU, then rendering on the GPU.
            let (wall0, run0) = (tsc(), thread_cycles());
            (at, sum) = cpu_work(&chain, at, sum, args.cpu_work);
            let (wall1, run1) = (tsc(), thread_cycles());
            // SAFETY: resources and views created on this device.
            unsafe {
                for i in 0..args.gpu_copies as usize {
                    context.CopyResource(&load[i % 2], &load[(i + 1) % 2]);
                }
                let shade = (frame % 256) as f32 / 255.0;
                context.ClearRenderTargetView(&rtv, &[shade, 1.0 - shade, 0.5, 1.0]);
            }
            let call = Instant::now();
            // SAFETY: valid swap chain; tearing was allowed at creation.
            unsafe { swap_chain.Present(0, DXGI_PRESENT_ALLOW_TEARING) }.ok()?;
            let done = Instant::now();
            frame += 1;
            match end {
                None if done >= warmup => {
                    end = Some(done + Duration::from_secs_f64(args.seconds));
                }
                Some(end) if done >= end => break,
                Some(_) => {
                    // SAFETY: no preconditions.
                    cpus[unsafe { GetCurrentProcessorNumber() } as usize % 64] += 1;
                    work_wall += wall1 - wall0;
                    work_run += run1 - run0;
                    intervals.push(ms(done - last));
                    busy.push(ms(call - last));
                    presents.push(ms(done - call));
                }
                None => {}
            }
            last = done;
        }

        let frames = intervals.len();
        let total: f64 = intervals.iter().sum();
        intervals.sort_by(f64::total_cmp);
        let worst = &intervals[frames - frames.div_ceil(100)..];
        let cpus: Vec<String> = (0..64)
            .filter(|&i| cpus[i] > 0)
            .map(|i| format!("{i}:{}", cpus[i]))
            .collect();
        println!(
            "adapter=\"{}\" frames={frames} fps={:.1} low1={:.1} cpu_ms={:.3} present_ms={:.3} ran_pct={:.2} cpus={}",
            name.trim_end_matches('\0'),
            1000.0 * frames as f64 / total,
            1000.0 * worst.len() as f64 / worst.iter().sum::<f64>(),
            mean(&busy),
            mean(&presents),
            100.0 * work_run as f64 / work_wall as f64,
            cpus.join(","),
        );
        Ok(())
    }

    /// A random cycle through every entry (Sattolo), from a fixed seed.
    fn chain(len: usize) -> Vec<u32> {
        let mut chain: Vec<u32> = (0..len as u32).collect();
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        for i in (1..len).rev() {
            x = xorshift(x);
            chain.swap(i, (x % i as u64) as usize);
        }
        chain
    }

    /// A fixed amount of work, unlike a timed busy loop: when something
    /// slows the CPU down (another thread, memory contention), the frame takes
    /// longer, as in a game. Each step follows the chain (a cache miss) then
    /// computes a little.
    fn cpu_work(chain: &[u32], mut at: u32, mut sum: u64, steps: u32) -> (u32, u64) {
        for _ in 0..steps {
            at = chain[at as usize];
            for _ in 0..16 {
                sum = xorshift(sum ^ u64::from(at));
            }
        }
        (at, std::hint::black_box(sum))
    }

    fn xorshift(mut x: u64) -> u64 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^ (x << 17)
    }

    fn tsc() -> u64 {
        // SAFETY: reads the time-stamp counter, always available on x86-64.
        unsafe { std::arch::x86_64::_rdtsc() }
    }

    /// TSC ticks this thread has run for (preemptions and interrupts left out).
    fn thread_cycles() -> u64 {
        let mut cycles = 0;
        // SAFETY: pseudo-handle of this thread, valid out-pointer.
        let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        cycles
    }

    fn ms(d: Duration) -> f64 {
        d.as_secs_f64() * 1000.0
    }

    fn mean(values: &[f64]) -> f64 {
        values.iter().sum::<f64>() / values.len() as f64
    }

    fn create_window() -> Result<HWND> {
        extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            // SAFETY: forwards what the system passed.
            unsafe { DefWindowProcW(hwnd, msg, w, l) }
        }
        // SAFETY: the class and window outlive the process's use of them; the
        // strings are static.
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: w!("SpoolBenchGame"),
                ..Default::default()
            };
            if RegisterClassExW(&class) == 0 {
                bail!("cannot register the window class");
            }
            Ok(CreateWindowExW(
                WS_EX_TOPMOST,
                w!("SpoolBenchGame"),
                w!("Spool bench game"),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                GetSystemMetrics(SM_CXSCREEN),
                GetSystemMetrics(SM_CYSCREEN),
                None,
                None,
                Some(instance.into()),
                None,
            )?)
        }
    }

    fn pump() {
        let mut msg = MSG::default();
        // SAFETY: valid out-pointer; messages of this thread's window.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn create_device(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
        let (mut device, mut context) = (None, None);
        // SAFETY: valid adapter; out-pointers live for the call.
        unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        Ok((device.context("no device")?, context.context("no context")?))
    }

    fn gpu_texture(device: &ID3D11Device) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: GPU_TEXTURE,
            Height: GPU_TEXTURE,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        // SAFETY: valid descriptor and out-pointer.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        texture.context("no texture")
    }
}
