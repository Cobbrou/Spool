//! Phase 0, spikes 1-4: Windows.Graphics.Capture -> D3D11 texture -> encoder -> replay buffer.
//!
//! Captures a monitor (or a window) through WGC on a free-threaded frame pool,
//! copies each frame GPU-to-GPU into a texture we own (what the pipeline will
//! hand to the encoder) and reports the CPU cost of the frame callback, the
//! capture latency, the frame pacing and the process CPU usage.
//!
//! Throwaway code: see tools/spike-wgc/README.md for usage and results.

#[cfg(not(windows))]
fn main() {
    eprintln!("spike-wgc only runs on Windows");
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    imp::run()
}

#[cfg(windows)]
mod imp {
    #[cfg(feature = "encode")]
    mod audio;
    #[cfg(feature = "encode")]
    mod clip;
    #[cfg(feature = "encode")]
    mod encode;

    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use anyhow::{Context, Result, bail};
    use windows::Foundation::TypedEventHandler;
    use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Win32::Foundation::{FILETIME, HMODULE, POINT};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1};
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetProcessTimes, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
        ProcessPowerThrottling, SetProcessInformation,
    };
    use windows::Win32::System::WinRT::Direct3D11::{
        CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
    };
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::{HSTRING, IInspectable, Interface, factory};

    struct Args {
        seconds: u64,
        adapter: u32,
        window: Option<String>,
        /// FFmpeg encoder name (spike 2), e.g. h264_nvenc, h264_qsv, h264_amf.
        encode: Option<String>,
        output: String,
        fps: u32,
        bitrate_mbps: i64,
        /// GraphicsCaptureSession.MinUpdateInterval (Windows 11 24H2+), if set.
        min_interval_us: Option<i64>,
        /// Number of buffers of the WGC frame pool.
        pool: i32,
        /// Spike 3: replay buffer length (s); clips are saved from it instead
        /// of writing `output` continuously.
        buffer_secs: Option<u32>,
        clip_secs: u32,
        save_every_secs: u64,
        /// Spike 4: audio tracks recorded into the buffer with the video.
        system_audio: bool,
        microphone: bool,
        /// EcoQoS for the whole process: Windows runs it on efficiency cores at
        /// low clocks, leaving the performance cores and the power budget to the game.
        eco: bool,
    }

    fn parse_args() -> Result<Args> {
        let mut args = Args {
            seconds: 10,
            adapter: 0,
            window: None,
            encode: None,
            output: "spike.mp4".into(),
            fps: 60,
            bitrate_mbps: 20,
            min_interval_us: None,
            pool: 2,
            buffer_secs: None,
            clip_secs: 30,
            save_every_secs: 20,
            system_audio: false,
            microphone: false,
            eco: false,
        };
        let mut it = std::env::args().skip(1);
        while let Some(flag) = it.next() {
            let mut value = || it.next().with_context(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--seconds" => args.seconds = value()?.parse()?,
                "--adapter" => args.adapter = value()?.parse()?,
                "--window" => args.window = Some(value()?),
                "--encode" => args.encode = Some(value()?),
                "--output" => args.output = value()?,
                "--fps" => args.fps = value()?.parse()?,
                "--bitrate" => args.bitrate_mbps = value()?.parse()?,
                "--monitor" => args.window = None,
                "--min-interval-us" => args.min_interval_us = Some(value()?.parse()?),
                "--pool" => args.pool = value()?.parse()?,
                "--buffer" => args.buffer_secs = Some(value()?.parse()?),
                "--clip" => args.clip_secs = value()?.parse()?,
                "--save-every" => args.save_every_secs = value()?.parse()?,
                "--system-audio" => args.system_audio = true,
                "--mic" => args.microphone = true,
                "--eco" => args.eco = true,
                _ => bail!(
                    "unknown argument {flag}\nusage: spike-wgc [--seconds N] [--adapter I] [--window \"exact title\"] \
                     [--monitor] [--min-interval-us N] [--pool N] [--eco] \
                     [--encode h264_nvenc|h264_qsv|h264_amf [--output spike.mp4] [--fps 60] [--bitrate 20] \
                     [--buffer SECS [--clip 30] [--save-every 20] [--system-audio] [--mic]]]"
                ),
            }
        }
        if args.buffer_secs.is_some() && args.encode.is_none() {
            bail!("--buffer needs --encode");
        }
        if (args.system_audio || args.microphone) && args.buffer_secs.is_none() {
            bail!("--system-audio and --mic need --buffer");
        }
        if args.encode.is_some() && cfg!(not(feature = "encode")) {
            bail!(
                "--encode needs the `encode` feature: cargo run -p spike-wgc --release --features encode"
            );
        }
        Ok(args)
    }

    /// Everything the frame callback touches. The callbacks of a free-threaded
    /// pool run on a thread-pool thread; the mutex serializes them.
    struct State {
        context: ID3D11DeviceContext,
        device: ID3D11Device,
        /// GPU texture we own, created on the first frame.
        target: Option<(ID3D11Texture2D, u32, u32)>,
        qpc_per_100ns: f64,
        /// Pre-allocated: no allocation in the callback.
        callback_us: Vec<f64>,
        latency_us: Vec<f64>,
        frame_times_100ns: Vec<i64>,
        size_changes: u32,
    }

    pub fn run() -> Result<()> {
        let args = parse_args()?;
        if args.eco {
            set_eco_qos()?;
        }

        // SAFETY: initializes WinRT on this thread; no preconditions. Fails
        // harmlessly if the thread is already initialized.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };

        // SAFETY: plain DXGI factory creation and adapter enumeration.
        let adapter = unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            factory
                .EnumAdapters1(args.adapter)
                .with_context(|| format!("no DXGI adapter at index {}", args.adapter))?
        };
        // SAFETY: the adapter is valid.
        let desc = unsafe { adapter.GetDesc1()? };
        let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(128);
        println!(
            "adapter {}: {}",
            args.adapter,
            String::from_utf16_lossy(&desc.Description[..len])
        );

        let mut device = None;
        let mut context = None;
        // SAFETY: out-pointers are valid for the duration of the call.
        unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                // Video support: NV12 textures and the video processor (spike 2).
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device: ID3D11Device = device.context("D3D11CreateDevice returned no device")?;
        let context = context.context("D3D11CreateDevice returned no context")?;

        // SAFETY: wraps our DXGI device into a WinRT IDirect3DDevice.
        let rt_device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)? }
                .cast()?;

        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = match &args.window {
            // SAFETY: the window handle comes from FindWindowW and is checked.
            Some(title) => unsafe {
                let hwnd = FindWindowW(None, &HSTRING::from(title.as_str()))
                    .with_context(|| format!("no window titled {title:?}"))?;
                interop.CreateForWindow(hwnd)?
            },
            // SAFETY: MonitorFromPoint with DEFAULTTOPRIMARY always returns a monitor.
            None => unsafe {
                let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
                interop.CreateForMonitor(monitor)?
            },
        };
        let size = item.Size()?;
        println!(
            "capturing {:?} ({}x{}) for {} s",
            item.DisplayName()?.to_string_lossy(),
            size.Width,
            size.Height,
            args.seconds
        );

        let mut qpc_freq = 0;
        // SAFETY: valid out-pointer; never fails on Windows XP and later.
        unsafe { QueryPerformanceFrequency(&mut qpc_freq)? };
        let capacity = (args.seconds as usize + 1) * 500; // up to 500 fps
        let state = Arc::new(Mutex::new(State {
            context,
            device,
            target: None,
            qpc_per_100ns: qpc_freq as f64 / 10_000_000.0,
            callback_us: Vec::with_capacity(capacity),
            latency_us: Vec::with_capacity(capacity),
            frame_times_100ns: Vec::with_capacity(capacity),
            size_changes: 0,
        }));

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &rt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            args.pool,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        // Optional (Windows 11): ignore failures on older builds.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        if let Some(us) = args.min_interval_us {
            session.SetMinUpdateInterval(windows::Foundation::TimeSpan { duration: us * 10 })?;
        }
        println!(
            "min update interval: {} us, frame pool: {} buffers",
            session.MinUpdateInterval().map_or(-1, |t| t.duration / 10),
            args.pool
        );

        let handler_pool = pool.clone();
        let handler_state = Arc::clone(&state);
        pool.FrameArrived(
            &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                let start = Instant::now();
                let frame = handler_pool.TryGetNextFrame()?;
                let Ok(mut s) = handler_state.lock() else {
                    return Ok(());
                };
                let s = &mut *s;
                let frame_time = frame.SystemRelativeTime()?.duration;
                let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                // SAFETY: the surface of a D3D11 frame pool is an ID3D11Texture2D.
                let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };

                let mut desc = D3D11_TEXTURE2D_DESC::default();
                // SAFETY: valid texture and out-pointer.
                unsafe { texture.GetDesc(&mut desc) };
                match &s.target {
                    Some((_, w, h)) if (*w, *h) == (desc.Width, desc.Height) => {}
                    _ => {
                        // First frame or resize: (re)allocate our texture.
                        if s.target.is_some() {
                            s.size_changes += 1;
                        }
                        let own = D3D11_TEXTURE2D_DESC {
                            // Input of the video processor (spike 2).
                            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0)
                                as u32,
                            MiscFlags: 0,
                            CPUAccessFlags: 0,
                            ..desc
                        };
                        let mut target = None;
                        // SAFETY: valid descriptor and out-pointer.
                        unsafe { s.device.CreateTexture2D(&own, None, Some(&mut target))? };
                        s.target = target.map(|t| (t, desc.Width, desc.Height));
                    }
                }
                if let Some((target, _, _)) = &s.target {
                    // SAFETY: same size and format, both on our device. GPU-to-GPU copy.
                    unsafe { s.context.CopyResource(target, &texture) };
                }
                frame.Close()?;

                let mut now = 0;
                // SAFETY: valid out-pointer.
                unsafe { QueryPerformanceCounter(&mut now)? };
                let latency_100ns = now as f64 / s.qpc_per_100ns - frame_time as f64;
                if s.callback_us.len() < s.callback_us.capacity() {
                    s.callback_us.push(start.elapsed().as_secs_f64() * 1e6);
                    s.latency_us.push(latency_100ns / 10.0);
                    s.frame_times_100ns.push(frame_time);
                }
                Ok(())
            }),
        )?;

        #[cfg(feature = "encode")]
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(feature = "encode")]
        let encoder = match &args.encode {
            Some(name) => {
                // The encoder (and QSV's runtime) use the immediate context from
                // their own threads.
                let multithread: windows::Win32::Graphics::Direct3D11::ID3D11Multithread = state
                    .lock()
                    .map_err(|_| anyhow::anyhow!("state poisoned"))?
                    .device
                    .cast()?;
                // SAFETY: plain flag on a valid device.
                let _ = unsafe { multithread.SetMultithreadProtected(true) };
                let settings = encode::Settings {
                    encoder: name.clone(),
                    output: args.output.clone(),
                    fps: args.fps,
                    bitrate: args.bitrate_mbps * 1_000_000,
                    // NV12 needs even dimensions.
                    width: size.Width as u32 & !1,
                    height: size.Height as u32 & !1,
                    // Codec time base 1/fps: one tick per frame.
                    buffer: args.buffer_secs.map(|secs| {
                        Arc::new(Mutex::new(spool_buffer::ReplayBuffer::new(
                            i64::from(secs * args.fps),
                            usize::MAX,
                        )))
                    }),
                    // Buffer mode: all tracks on the QPC timeline from now.
                    origin_100ns: args.buffer_secs.map(|_| qpc_100ns()),
                };
                let mut audio_threads = Vec::new();
                let mut audio_tracks = Vec::new();
                for (enabled, source) in [
                    (args.system_audio, audio::Source::System),
                    (args.microphone, audio::Source::Microphone),
                ] {
                    if let (true, Some(origin), Some(secs)) =
                        (enabled, settings.origin_100ns, args.buffer_secs)
                    {
                        let (handle, track) =
                            audio::spawn(source, origin, secs, Arc::clone(&stop))?;
                        println!(
                            "audio: {} track ({}), AAC 48 kHz stereo 160 kb/s",
                            source.name(),
                            track.device
                        );
                        audio_threads.push((source, handle));
                        audio_tracks.push(track);
                    }
                }
                let buffer = settings.buffer.clone();
                let target = match args.buffer_secs {
                    Some(secs) => format!(
                        "{secs} s buffer, {} s clip every {} s",
                        args.clip_secs, args.save_every_secs
                    ),
                    None => args.output.clone(),
                };
                println!(
                    "encoding with {name}: {}x{} @ {} fps, {} Mb/s CBR -> {target}",
                    settings.width, settings.height, args.fps, args.bitrate_mbps
                );
                let (handle, codecpar, time_base) =
                    encode::spawn(Arc::clone(&state), Arc::clone(&stop), settings)?;
                let saver = match buffer {
                    Some(buffer) => Some((
                        Arc::clone(&buffer),
                        clip::spawn(
                            buffer,
                            Arc::clone(&stop),
                            clip::Settings {
                                clip_ticks: i64::from(args.clip_secs * args.fps),
                                every: Duration::from_secs(args.save_every_secs),
                                prefix: args.output.trim_end_matches(".mp4").into(),
                                codecpar,
                                time_base,
                                audio: audio_tracks,
                            },
                        )?,
                    )),
                    None => None,
                };
                Some((handle, saver, audio_threads))
            }
            None => None,
        };

        let cpu_before = process_cpu()?;
        let wall = Instant::now();
        session.StartCapture()?;
        std::thread::sleep(Duration::from_secs(args.seconds));
        #[cfg(feature = "encode")]
        let encode_stats = match encoder {
            Some((handle, saver, audio_threads)) => {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                let stats = handle
                    .join()
                    .map_err(|_| anyhow::anyhow!("encode thread panicked"))??;
                let mut audio_stats = Vec::new();
                for (source, handle) in audio_threads {
                    let s = handle
                        .join()
                        .map_err(|_| anyhow::anyhow!("audio thread panicked"))??;
                    audio_stats.push((source, s));
                }
                let saves = match saver {
                    Some((buffer, saver)) => {
                        let saves = saver
                            .join()
                            .map_err(|_| anyhow::anyhow!("mux-writer thread panicked"))??;
                        let buffer = buffer
                            .lock()
                            .map_err(|_| anyhow::anyhow!("buffer poisoned"))?;
                        Some((saves, buffer.bytes(), buffer.duration()))
                    }
                    None => None,
                };
                Some((stats, saves, audio_stats))
            }
            None => None,
        };
        session.Close()?;
        pool.Close()?;
        let wall = wall.elapsed();
        let cpu = process_cpu()? - cpu_before;

        let s = state
            .lock()
            .map_err(|_| anyhow::anyhow!("frame callback panicked"))?;
        report(&s, wall, cpu);
        #[cfg(feature = "encode")]
        if let Some((e, saves, audio_stats)) = encode_stats {
            report_encode(&e, &args);
            for (source, a) in &audio_stats {
                report_audio(*source, a);
            }
            if let Some((saves, bytes, ticks)) = saves {
                report_buffer(&e, &saves, bytes, ticks, &args);
            }
        }
        Ok(())
    }

    /// QPC time in 100 ns units: the clock of WGC and WASAPI timestamps.
    #[cfg(feature = "encode")]
    fn qpc_100ns() -> i64 {
        let (mut now, mut freq) = (0, 0);
        // SAFETY: valid out-pointers; neither call fails on Windows XP and later.
        unsafe {
            let _ = QueryPerformanceCounter(&mut now);
            let _ = QueryPerformanceFrequency(&mut freq);
        }
        (i128::from(now) * 10_000_000 / i128::from(freq.max(1))) as i64
    }

    #[cfg(feature = "encode")]
    fn report_audio(source: audio::Source, a: &audio::Stats) {
        println!("--- audio ({})", source.name());
        println!(
            "WASAPI packets:        {} ({:.1}/s), {} frames, {} silent, {} discontinuities",
            a.packets,
            a.packets as f64 / a.seconds,
            a.frames,
            a.silent_packets,
            a.discontinuities
        );
        println!(
            "timeline:              {} silence insertions ({:.1} s), {:.1} ms dropped",
            a.insertions,
            a.inserted as f64 / 48_000.0,
            a.dropped as f64 / 48.0
        );
        // Offset of the first and last tenth: the difference is the drift.
        let tenth = (a.offset_us.len() / 10).max(1);
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
        if a.offset_us.len() >= 2 * tenth {
            println!(
                "offset vs QPC (us):    {}  first 10 % {:.0}, last 10 % {:.0}",
                percentiles(&a.offset_us),
                mean(&a.offset_us[..tenth]),
                mean(&a.offset_us[a.offset_us.len() - tenth..])
            );
        }
        let busy_ms = a.wake_us.iter().sum::<f64>() / 1000.0;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        println!(
            "wake CPU (us):         {}  total {:.3} % of all {cores} cores",
            percentiles(&a.wake_us),
            busy_ms / 1000.0 / a.seconds / cores as f64 * 100.0
        );
        println!(
            "AAC:                   {} packets, {:.0} kb/s",
            a.aac_packets,
            a.aac_bytes as f64 * 8.0 / a.seconds / 1000.0
        );
    }

    #[cfg(feature = "encode")]
    fn report_encode(e: &encode::Stats, args: &Args) {
        let secs = e.duration.as_secs_f64();
        println!(
            "--- encode ({})",
            args.encode.as_deref().unwrap_or_default()
        );
        println!(
            "ticks:                 {} ({:.1}/s), skipped {}, before first frame {}",
            e.ticks,
            e.ticks as f64 / secs,
            e.skipped_ticks,
            e.no_frame_ticks
        );
        println!(
            "tick CPU (us):         {}  (convert + submit + receive + mux)",
            percentiles(&e.tick_us)
        );
        let tick_ms = e.tick_us.iter().sum::<f64>() / 1000.0;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        println!(
            "tick CPU total:        {:.3} % of all {cores} cores ({tick_ms:.0} ms)",
            tick_ms / 1000.0 / secs / cores as f64 * 100.0
        );
        println!(
            "packets:               {} ({} keyframes), {:.1} MB, {:.2} Mb/s",
            e.packets,
            e.keyframes,
            e.bytes as f64 / 1e6,
            e.bytes as f64 * 8.0 / secs / 1e6
        );
        if args.buffer_secs.is_none() {
            println!("output:                {}", args.output);
        }
    }

    #[cfg(feature = "encode")]
    fn report_buffer(
        e: &encode::Stats,
        saves: &[clip::Save],
        bytes: usize,
        ticks: i64,
        args: &Args,
    ) {
        println!("--- replay buffer");
        println!(
            "held at the end:       {:.1} s, {:.1} MB",
            ticks as f64 / f64::from(args.fps),
            bytes as f64 / 1e6
        );
        println!(
            "push (us):             {}  (lock + push)",
            percentiles(&e.push_us)
        );
        for s in saves {
            println!(
                "saved {}: {:.2} s, {} packets, {:.1} MB, lock {:.0} us, remux + fsync + rename {:.1} ms",
                s.path,
                s.seconds,
                s.packets,
                s.bytes as f64 / 1e6,
                s.lock_us,
                s.write_ms
            );
        }
    }

    /// Opts the process into EcoQoS (Windows 11): efficiency cores, low clocks.
    fn set_eco_qos() -> Result<()> {
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
        // SAFETY: pseudo-handle of the current process; the pointer and size
        // describe a valid PROCESS_POWER_THROTTLING_STATE for this class.
        unsafe {
            SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                std::ptr::from_ref(&state).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        }
        .context("SetProcessInformation(ProcessPowerThrottling)")?;
        println!("EcoQoS on");
        Ok(())
    }

    /// Kernel + user CPU time of this process.
    fn process_cpu() -> Result<Duration> {
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: pseudo-handle of the current process, valid out-pointers.
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u)? };
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        Ok(Duration::from_nanos((ticks(k) + ticks(u)) * 100))
    }

    fn percentiles(values: &[f64]) -> String {
        if values.is_empty() {
            return "n/a".into();
        }
        let mut v = values.to_vec();
        v.sort_by(f64::total_cmp);
        let p = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
        format!(
            "p50 {:.1}  p99 {:.1}  max {:.1}",
            p(0.5),
            p(0.99),
            v[v.len() - 1]
        )
    }

    fn report(s: &State, wall: Duration, cpu: Duration) {
        let frames = s.callback_us.len();
        let intervals_ms: Vec<f64> = s
            .frame_times_100ns
            .windows(2)
            .map(|w| (w[1] - w[0]) as f64 / 10_000.0)
            .collect();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        println!(
            "frames:                {frames} ({:.1} fps)",
            frames as f64 / wall.as_secs_f64()
        );
        println!("callback CPU (us):     {}", percentiles(&s.callback_us));
        println!("capture latency (us):  {}", percentiles(&s.latency_us));
        println!("frame interval (ms):   {}", percentiles(&intervals_ms));
        println!("size changes:          {}", s.size_changes);
        let callback_ms = s.callback_us.iter().sum::<f64>() / 1000.0;
        println!(
            "callback CPU total:    {:.3} % of all {cores} cores ({callback_ms:.0} ms)",
            callback_ms / 1000.0 / wall.as_secs_f64() / cores as f64 * 100.0,
        );
        // GetProcessTimes is charged at clock-tick granularity: coarse for short bursts.
        println!(
            "process CPU (coarse):  {:.2} % of all {cores} cores ({:.0} ms over {:.1} s)",
            cpu.as_secs_f64() / wall.as_secs_f64() / cores as f64 * 100.0,
            cpu.as_secs_f64() * 1000.0,
            wall.as_secs_f64()
        );
        println!("note: WGC only delivers a frame when the captured content changes.");
    }
}
