// Flux Music: Flux that moves to the music flux-listener hears (bass pushes the fluid, mids speed the drift,
// treble / loudness brighten the lines). Calm Flux again when no levels arrive for two seconds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod music;
#[path = "../../projectm-music/src/sync.rs"]
#[allow(dead_code)]
mod follow_sync;
mod prefs;
#[cfg(windows)]
mod win;

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

use flux::{display_size::DisplaySize, Flux, Settings};
use prefs::Prefs;

fn settings(low_power: bool) -> Settings {
    // Raspberry Pi 4 (aarch64 Linux): settings light enough for its GPU.
    if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        return Settings {
            fluid_size: 64,
            pressure_iterations: 8,
            diffusion_iterations: 2,
            grid_spacing: 30,
            line_width: 17.0,
            line_length: 850.0,
            ..Settings::default()
        };
    }
    if low_power {
        // Half the fluid grid and fewer solver passes: the same look, much less GPU.
        return Settings { fluid_size: 64, pressure_iterations: 10, diffusion_iterations: 2, ..Settings::default() };
    }
    Settings::default()
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    size: Option<DisplaySize>,
    resize_pending: bool,
    scale_factor: f64,
}

impl Gpu {
    fn resize_before_draw(&mut self, window: &Window, flux: &mut Flux) {
        if !self.resize_pending {
            return;
        }
        self.resize_pending = false;
        let physical = window.inner_size();
        let next = DisplaySize::from_physical(
            physical.width,
            physical.height,
            self.scale_factor,
            self.device.limits().max_texture_dimension_2d,
        );
        if self.size == next {
            return;
        }
        if let Some(size) = next {
            self.config.width = size.physical_width;
            self.config.height = size.physical_height;
            self.surface.configure(&self.device, &self.config);
            flux.resize(
                &self.device,
                &self.queue,
                size.logical_width,
                size.logical_height,
                size.physical_width,
                size.physical_height,
            );
        }
        self.size = next;
    }
}

struct FluxApp {
    window: Option<Arc<Window>>,
    gpu: Option<Gpu>,
    flux: Option<Flux>,
    start: Instant,
    prefs: Prefs,
    receiver: music::Receiver,
    /// Follow (projectM's follow.txt): a leading device opening projectM makes this Flux Music switch to it.
    follow_sync: follow_sync::Sync,
    last_follow_check: Instant,
    reactor: music::Reactor,
    music_on: bool,
    last_frame: Instant,
    next_frame: Instant,
    frames_shown: u32,
    cursor: PhysicalPosition<f64>,
    /// Screensaver mode (FluxMusic.scr /s, and always on the Pi): every monitor, closes on any input.
    saver: bool,
    first_cursor: Option<PhysicalPosition<f64>>,
    rect_dirty: Option<Instant>,
    #[cfg(windows)]
    hwnd: windows_sys::Win32::Foundation::HWND,
    #[cfg(windows)]
    hotkeys: win::Hotkeys,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Windows screensaver arguments: /s runs it; /c (settings) and /p (preview) have nothing to show.
    let arg = std::env::args().nth(1).unwrap_or_default().to_lowercase();
    if ["/c", "-c", "/p", "-p"].iter().any(|a| arg.starts_with(a)) {
        return Ok(());
    }
    let saver = cfg!(not(windows)) || arg.starts_with("/s") || arg.starts_with("-s");
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    #[cfg(windows)]
    win::lower_priority();
    // One window at a time: a second launch would only fight the first for the music port.
    #[cfg(windows)]
    if !saver && win::already_running() {
        return Ok(());
    }

    let event_loop = EventLoop::new()?;
    let mut app = FluxApp {
        window: None,
        gpu: None,
        flux: None,
        start: Instant::now(),
        prefs: Prefs::load(),
        receiver: music::Receiver::new(),
        follow_sync: follow_sync::Sync::new(std::process::id() ^ 0x5f17),
        last_follow_check: Instant::now() - Duration::from_secs(10),
        reactor: music::Reactor::new(),
        music_on: false,
        last_frame: Instant::now(),
        next_frame: Instant::now(),
        frames_shown: 0,
        cursor: PhysicalPosition::new(0.0, 0.0),
        saver,
        first_cursor: None,
        rect_dirty: None,
        #[cfg(windows)]
        hwnd: std::ptr::null_mut(),
        #[cfg(windows)]
        hotkeys: win::Hotkeys::new(),
    };
    event_loop.run_app(&mut app)?;
    Ok(())
}

impl FluxApp {
    fn title(&self) -> String {
        // a name: the same in every language
        if self.music_on { "Flux Music ♪".into() } else { "Flux Music".into() }
    }

    fn frame_interval(&self) -> Duration {
        Duration::from_secs_f64(if self.prefs.low_power { 1.0 / 30.0 } else { 1.0 / 60.0 })
    }

    /// Applies on-top and borderless straight through Win32: winit's own setters re-show the window with
    /// SW_SHOW, which would activate it and pull a fullscreen game out of fullscreen.
    #[cfg(windows)]
    fn apply_window_prefs(&self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let hwnd = self.hwnd;
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let frame = WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
            let style = if self.prefs.borderless { (style & !frame) | WS_POPUP } else { (style & !WS_POPUP) | frame };
            SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
            win::no_activate(hwnd);
            let z = if self.prefs.on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
            SetWindowPos(hwnd, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
    }

    #[cfg(windows)]
    fn run(&mut self, cmd: win::Cmd, event_loop: &ActiveEventLoop) {
        use win::Cmd;
        match cmd {
            Cmd::OnTop => self.prefs.on_top = !self.prefs.on_top,
            Cmd::Borderless => self.prefs.borderless = !self.prefs.borderless,
            Cmd::LowPower => {
                self.prefs.low_power = !self.prefs.low_power;
                if let (Some(gpu), Some(flux)) = (self.gpu.as_ref(), self.flux.as_mut()) {
                    flux.update(&gpu.device, &gpu.queue, &Arc::new(settings(self.prefs.low_power)));
                }
            }
            Cmd::Lang(l) => self.prefs.lang = l,
            Cmd::Close => {
                self.save_rect();
                event_loop.exit();
            }
        }
        self.apply_window_prefs();
        if let Some(w) = &self.window {
            w.set_title(&self.title());
        }
        self.prefs.save();
        log::info!("{cmd:?}: {:?}", self.prefs);
    }

    fn save_rect(&mut self) {
        if let Some(w) = &self.window {
            if let (Ok(p), s) = (w.outer_position(), w.inner_size()) {
                if s.width > 0 && s.height > 0 && !w.is_minimized().unwrap_or(false) {
                    self.prefs.rect = Some([p.x, p.y, s.width as i32, s.height as i32]);
                    self.prefs.save();
                }
            }
        }
        self.rect_dirty = None;
    }
}

impl ApplicationHandler for FluxApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        #[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
        let attrs = if self.saver {
            // One borderless window over every monitor, like Flux.scr.
            let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for m in event_loop.available_monitors() {
                let (pos, size) = (m.position(), m.size());
                (x0, y0) = (x0.min(pos.x), y0.min(pos.y));
                (x1, y1) = (x1.max(pos.x + size.width as i32), y1.max(pos.y + size.height as i32));
            }
            Window::default_attributes()
                .with_title(self.title())
                .with_decorations(false)
                .with_visible(false)
                .with_resizable(false)
                .with_window_level(winit::window::WindowLevel::AlwaysOnTop)
                .with_position(PhysicalPosition::new(x0, y0))
                .with_inner_size(PhysicalSize::new((x1 - x0) as u32, (y1 - y0) as u32))
        } else {
            let mut a = Window::default_attributes()
                .with_title(self.title())
                .with_visible(false)
                .with_active(false)
                .with_resizable(true)
                .with_inner_size(winit::dpi::LogicalSize::new(960, 600));
            if let Some([x, y, w, h]) = self.prefs.rect {
                a = a.with_position(PhysicalPosition::new(x, y)).with_inner_size(PhysicalSize::new(w as u32, h as u32));
            }
            a
        };
        // Raspberry Pi: the whole screen, as a screensaver.
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        let attrs = Window::default_attributes()
            .with_title(self.title())
            .with_decorations(false)
            .with_fullscreen(Some(winit::window::Fullscreen::Borderless(None)));

        let window = Arc::new(event_loop.create_window(attrs).unwrap());

        #[cfg(windows)]
        if !self.saver {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(RawWindowHandle::Win32(h)) = window.window_handle().map(|h| h.as_raw()) {
                self.hwnd = h.hwnd.get() as _;
            }
            self.apply_window_prefs();
            // Borderless: the saved size is the whole window; set it after the frame is gone, or the window grows.
            // (Creating it frameless instead makes winit strip the frame for good, so the title bar never comes back.)
            if let (true, Some([x, y, w, h])) = (self.prefs.borderless, self.prefs.rect) {
                use windows_sys::Win32::UI::WindowsAndMessaging::*;
                unsafe { SetWindowPos(self.hwnd, std::ptr::null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
            }
        }
        if self.saver {
            window.set_cursor_visible(false);
        }

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env()); // honours WGPU_BACKEND (e.g. dx12 where a Vulkan driver crashes)
        let surface = instance.create_surface(window.clone()).unwrap();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .expect("Failed to find an appropriate adapter");
        log::info!("Adapter: {:?}", adapter.get_info().name);

        let caps = flux::BackendCaps {
            float32_filterable: adapter.features().contains(wgpu::Features::FLOAT32_FILTERABLE),
        };
        let mut features = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        if caps.float32_filterable {
            features |= wgpu::Features::FLOAT32_FILTERABLE;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_features: features,
            required_limits: adapter.limits(), // the GPU's own limits (the Pi 4 has fewer than wgpu's defaults)
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .expect("Failed to create device");

        let surface_caps = surface.get_capabilities(&adapter);
        // Plain SDR sRGB-encoded output, as Flux expects.
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8UnormSrgb,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        ]
        .into_iter()
        .find(|f| surface_caps.formats.contains(f))
        .unwrap_or(surface_caps.formats[0]);

        let physical = window.inner_size();
        let scale_factor = window.scale_factor();
        let size = DisplaySize::from_physical(physical.width, physical.height, scale_factor, device.limits().max_texture_dimension_2d);
        let initial = size.unwrap_or(DisplaySize::from_logical(1, 1, 1.0, 1).unwrap());
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: initial.physical_width,
            height: initial.physical_height,
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };
        if size.is_some() {
            surface.configure(&device, &config);
        }

        let flux = Flux::new(
            &device,
            &queue,
            format,
            initial.logical_width,
            initial.logical_height,
            initial.physical_width,
            initial.physical_height,
            caps,
            &Arc::new(settings(self.prefs.low_power)),
        )
        .unwrap();

        self.flux = Some(flux);
        self.gpu = Some(Gpu { device, queue, surface, config, size, resize_pending: false, scale_factor });
        self.window = Some(window);
        self.start = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        let Some(window) = self.window.clone() else { return };
        if window_id != window.id() {
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                if !self.saver {
                    self.save_rect();
                }
                event_loop.exit();
            }
            // Screensaver: closes on any input after its first second, like Flux.scr and flux-vulkan.
            WindowEvent::KeyboardInput { is_synthetic: false, .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::Touch(_)
                if self.saver && self.start.elapsed().as_secs_f64() > 1.0 =>
            {
                event_loop.exit()
            }
            WindowEvent::CursorMoved { position, .. } if self.saver && self.start.elapsed().as_secs_f64() > 1.0 => {
                match self.first_cursor {
                    None => self.first_cursor = Some(position),
                    Some(p) if (position.x - p.x).abs() > 10.0 || (position.y - p.y).abs() > 10.0 => event_loop.exit(),
                    _ => (),
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.cursor = position,
            #[cfg(windows)]
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right, .. } if !self.saver => {
                if let Some(cmd) = win::menu(self.hwnd, &self.prefs) {
                    self.run(cmd, event_loop);
                }
            }
            // Borderless: drag the middle to move, the outer 8 px to resize.
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } if self.prefs.borderless => {
                use winit::window::ResizeDirection::*;
                let s = window.inner_size();
                let (x, y, e) = (self.cursor.x, self.cursor.y, 8.0);
                let (l, r, t, b) = (x < e, x > s.width as f64 - e, y < e, y > s.height as f64 - e);
                let dir = match (l, r, t, b) {
                    (true, _, true, _) => Some(NorthWest),
                    (_, true, true, _) => Some(NorthEast),
                    (true, _, _, true) => Some(SouthWest),
                    (_, true, _, true) => Some(SouthEast),
                    (true, ..) => Some(West),
                    (_, true, ..) => Some(East),
                    (_, _, true, _) => Some(North),
                    (.., true) => Some(South),
                    _ => None,
                };
                let _ = match dir {
                    Some(d) => window.drag_resize_window(d),
                    None => window.drag_window(),
                };
            }
            WindowEvent::Moved(_) => self.rect_dirty = Some(Instant::now()),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.resize_pending = true;
                    gpu.scale_factor = window.scale_factor();
                }
                self.rect_dirty = Some(Instant::now());
            }
            WindowEvent::RedrawRequested => self.draw(&window),
            _ => (),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Follow covers the visual: announce Flux Music when leading; switch to projectM when the leader does.
        self.follow_sync.poll();
        let asked = std::mem::take(&mut self.follow_sync.asked);
        if self.last_follow_check.elapsed() > Duration::from_secs(2) || asked {
            let first = self.last_follow_check.elapsed() > Duration::from_secs(5);
            self.last_follow_check = Instant::now();
            if !follow_sync::follow_setting() && (first || asked) {
                self.follow_sync.announce_app("flux_music");
            }
        }
        if let Some(app) = self.follow_sync.app.take() {
            // Not the Windows screensaver (FluxMusic.scr /s); on the Pi, Flux Music always runs in its full-screen mode.
            let switchable = !(cfg!(windows) && self.saver);
            if switchable && app == "projectm" && follow_sync::follow_setting() && follow_sync::launch("projectm") {
                event_loop.exit();
                return;
            }
        }
        #[cfg(windows)]
        if !self.saver {
            if let Some(cmd) = self.hotkeys.poll() {
                self.run(cmd, event_loop);
            }
        }
        if !self.saver && self.rect_dirty.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) {
            self.save_rect();
        }
        let Some(window) = self.window.as_ref() else { return };
        // Hidden windows get no redraws on Windows: show it after half a second anyway.
        if self.frames_shown < 2 && self.start.elapsed() > Duration::from_millis(500) {
            self.frames_shown = 2;
            #[cfg(windows)]
            if self.saver { window.set_visible(true) } else { win::show_no_activate(self.hwnd) }
            #[cfg(not(windows))]
            window.set_visible(true);
        }
        let now = Instant::now();
        if now >= self.next_frame {
            window.request_redraw();
            self.next_frame += self.frame_interval();
            if self.next_frame < now {
                self.next_frame = now + self.frame_interval();
            }
        }
        // Wake for the next frame (60 or 30 fps), and at least every 50 ms for the hotkeys.
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame.min(now + Duration::from_millis(50))));
    }
}

impl FluxApp {
    fn draw(&mut self, window: &Window) {
        let dt = self.last_frame.elapsed().as_secs_f32().min(0.1);
        self.last_frame = Instant::now();
        let levels = self.receiver.poll();
        let knobs = self.reactor.step(levels, dt);
        if levels.is_some() != self.music_on {
            self.music_on = levels.is_some();
            log::info!("music {}", if self.music_on { "on" } else { "off" });
            window.set_title(&self.title());
        }

        let (Some(gpu), Some(flux)) = (self.gpu.as_mut(), self.flux.as_mut()) else { return };
        flux.set_music(knobs.push, knobs.drift, knobs.brightness);
        let (bx, by, bs) = self.reactor.burst;
        flux.set_burst(bx, by, bs);
        gpu.resize_before_draw(window, flux);
        if gpu.size.is_none() {
            return;
        }

        let frame = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated => {
                gpu.surface.configure(&gpu.device, &gpu.config);
                return;
            }
            _ => return, // timeout or occluded: try again next frame
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("flux-music") });
        flux.animate(&gpu.device, &gpu.queue, &mut encoder, &view, None, self.start.elapsed().as_secs_f64() * 1000.0);
        gpu.queue.submit(Some(encoder.finish()));
        window.pre_present_notify();
        gpu.queue.present(frame);

        // Shown only after the first frames are drawn (no white flash), and without activating.
        self.frames_shown += 1;
        if self.frames_shown == 2 {
            #[cfg(windows)]
            if self.saver { window.set_visible(true) } else { win::show_no_activate(self.hwnd) }
            #[cfg(not(windows))]
            window.set_visible(true);
        }
    }
}
