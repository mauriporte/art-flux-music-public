//! Flux Music inside a macOS screensaver (FluxMusic.saver, run by legacyScreenSaver). The Objective-C view
//! (../saver/FluxMusicView.m) hands each screen's CAMetalLayer to `fxm_new` and calls `fxm_frame` per frame.
//! One music socket per process: legacyScreenSaver makes a view per screen (and one for the preview).

#[allow(dead_code)] // Receiver::new is for the window app; here the socket comes from bind()
#[path = "../../flux-music/src/music.rs"]
mod music;

use std::ffi::c_void;
use std::net::UdpSocket;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use flux::{display_size::DisplaySize, Flux, Settings};

/// Levels shared by every view in this process.
fn levels() -> Option<[f32; 4]> {
    static RX: OnceLock<Mutex<music::Receiver>> = OnceLock::new();
    RX.get_or_init(|| Mutex::new(music::Receiver::from_socket(bind())))
        .lock()
        .map(|mut r| r.poll())
        .unwrap_or(None)
}

/// Port reuse: legacyScreenSaver often stays alive after the saver stops, so an older process may hold the port.
fn bind() -> Option<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    let _ = s.set_reuse_address(true);
    let _ = s.set_reuse_port(true);
    let addr: std::net::SocketAddr = ([0, 0, 0, 0], music::PORT).into();
    if let Err(e) = s.bind(&addr.into()) {
        log::error!("music: cannot listen on UDP {}: {e}", music::PORT);
        return None;
    }
    s.set_nonblocking(true).ok()?;
    Some(s.into())
}

pub struct Saver {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    flux: Flux,
    size: (u32, u32),
    start: Instant,
    last: Instant,
    reactor: music::Reactor,
}

/// `layer`: a CAMetalLayer the caller keeps alive until `fxm_free`; physical size and scale of the view.
/// Returns null when there is no Metal GPU.
#[no_mangle]
pub unsafe extern "C" fn fxm_new(layer: *mut c_void, width: u32, height: u32, scale: f64) -> *mut Saver {
    match new(layer, width, height, scale) {
        Some(s) => Box::into_raw(Box::new(s)),
        None => std::ptr::null_mut(),
    }
}

unsafe fn new(layer: *mut c_void, width: u32, height: u32, scale: f64) -> Option<Saver> {
    let instance = wgpu::Instance::default();
    let surface = instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer)).ok()?;
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: false,
        compatible_surface: Some(&surface),
        apply_limit_buckets: false,
    }))
    .ok()?;
    let caps = flux::BackendCaps { float32_filterable: adapter.features().contains(wgpu::Features::FLOAT32_FILTERABLE) };
    let mut features = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
    if caps.float32_filterable {
        features |= wgpu::Features::FLOAT32_FILTERABLE;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        required_features: features,
        required_limits: adapter.limits(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
    }))
    .ok()?;
    let sc = surface.get_capabilities(&adapter);
    let format = [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm]
        .into_iter()
        .find(|f| sc.formats.contains(f))
        .unwrap_or(sc.formats[0]);
    let d = DisplaySize::from_physical(width.max(1), height.max(1), scale, device.limits().max_texture_dimension_2d)?;
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: d.physical_width,
        height: d.physical_height,
        present_mode: wgpu::PresentMode::AutoVsync,
        desired_maximum_frame_latency: 2,
        alpha_mode: sc.alpha_modes[0],
        view_formats: vec![],
        color_space: wgpu::SurfaceColorSpace::Srgb,
    };
    surface.configure(&device, &config);
    // The Intel HD 520: the same lighter grid as Flux Music's low-power mode.
    let settings = Settings { fluid_size: 64, pressure_iterations: 10, diffusion_iterations: 2, ..Settings::default() };
    let flux = Flux::new(
        &device,
        &queue,
        format,
        d.logical_width,
        d.logical_height,
        d.physical_width,
        d.physical_height,
        caps,
        &Arc::new(settings),
    )
    .ok()?;
    Some(Saver {
        device,
        queue,
        surface,
        config,
        flux,
        size: (width, height),
        start: Instant::now(),
        last: Instant::now(),
        reactor: music::Reactor::new(),
    })
}

/// Draws one frame, resizing first when the view's physical size changed. Returns 1 while music moves it.
#[no_mangle]
pub unsafe extern "C" fn fxm_frame(s: *mut Saver, width: u32, height: u32, scale: f64) -> i32 {
    let Some(s) = s.as_mut() else { return 0 };
    if (width, height) != s.size && width > 0 && height > 0 {
        s.size = (width, height);
        if let Some(d) = DisplaySize::from_physical(width, height, scale, s.device.limits().max_texture_dimension_2d) {
            (s.config.width, s.config.height) = (d.physical_width, d.physical_height);
            s.surface.configure(&s.device, &s.config);
            s.flux.resize(&s.device, &s.queue, d.logical_width, d.logical_height, d.physical_width, d.physical_height);
        }
    }
    let dt = s.last.elapsed().as_secs_f32().min(0.1);
    s.last = Instant::now();
    let l = levels();
    let k = s.reactor.step(l, dt);
    s.flux.set_music(k.push, k.drift, k.brightness);
    let (bx, by, bs) = s.reactor.burst;
    s.flux.set_burst(bx, by, bs);
    let frame = match s.surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
        wgpu::CurrentSurfaceTexture::Outdated => {
            s.surface.configure(&s.device, &s.config);
            return l.is_some() as i32;
        }
        _ => return l.is_some() as i32,
    };
    let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut enc = s.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("flux-saver") });
    s.flux.animate(&s.device, &s.queue, &mut enc, &view, None, s.start.elapsed().as_secs_f64() * 1000.0);
    s.queue.submit(Some(enc.finish()));
    s.queue.present(frame);
    l.is_some() as i32
}

/// Only the music socket, for the network test: 1 once any FXM1 packet has arrived.
#[no_mangle]
pub extern "C" fn fxm_music_now() -> i32 {
    levels().is_some() as i32
}

#[no_mangle]
pub unsafe extern "C" fn fxm_free(s: *mut Saver) {
    if !s.is_null() {
        drop(Box::from_raw(s));
    }
}
