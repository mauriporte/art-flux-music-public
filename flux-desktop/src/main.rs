// Disable the console window that pops up when you launch the .exe
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use image::RgbaImage;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};

#[cfg(target_os = "macos")]
use winit::platform::macos::WindowAttributesExtMacOS;

use flux::{display_size::DisplaySize, Flux, Settings};

struct App {
    runtime: tokio::runtime::Runtime,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,

    flux: Flux,
    _settings: Arc<Settings>,

    color_image: Arc<Mutex<Option<RgbaImage>>>,
}

enum Msg {
    DecodedImage,
}

impl App {
    fn handle_pending_messages(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::DecodedImage => {
                    if let Some(image) = &*self.color_image.lock().unwrap() {
                        self.flux.sample_colors_from_image(device, queue, image);
                    }
                }
            }
        }
    }

    pub fn decode_image(&self, encoded_bytes: Vec<u8>) {
        let tx = self.tx.clone();
        let color_image = Arc::clone(&self.color_image);
        self.runtime.spawn(async move {
            match flux::render::color::Context::decode_color_texture(&encoded_bytes) {
                Ok(image) => {
                    {
                        let mut boop = color_image.lock().unwrap();
                        *boop = Some(image);
                    }
                    if tx.send(Msg::DecodedImage).await.is_err() {
                        log::error!("Failed to send decoded image message");
                    }
                }
                Err(err) => log::error!("{}", err),
            }
        });
        log::debug!("Spawned image decoding task");
    }
}

struct GpuState {
    device: wgpu::Device,
    command_queue: wgpu::Queue,
    window_surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    size: Option<DisplaySize>,
    resize_pending: bool,
    scale_factor: f64,
}

impl GpuState {
    fn resize_before_draw(&mut self, window: &Window, flux: &mut Flux) {
        if !self.resize_pending {
            return;
        }
        self.resize_pending = false;
        // ScaleFactorChanged can precede the OS's final Resized event. Read
        // the current physical dimensions after both events, before drawing.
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
            if self.size.is_none()
                || self.config.width != size.physical_width
                || self.config.height != size.physical_height
            {
                self.config.width = size.physical_width;
                self.config.height = size.physical_height;
                self.window_surface.configure(&self.device, &self.config);
            }
            flux.resize(
                &self.device,
                &self.command_queue,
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
    runtime: tokio::runtime::Runtime,
    window: Option<Arc<Window>>,
    gpu: Option<GpuState>,
    app: Option<App>,
    start: std::time::Instant,
    // Screensaver: cursor position at start; leaving it by > 10 px ends the saver.
    first_cursor: Option<(f64, f64)>,
    // Window stays hidden until a frame is drawn, so no blank white window flashes first.
    frames_shown: u32,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Windows screensaver args: /s run, /c settings, /p <hwnd> preview.
    // shortcut: no settings dialog or preview pane; /c and /p just exit.
    let arg = std::env::args().nth(1).unwrap_or_default().to_lowercase();
    if arg.starts_with("/c") || arg.starts_with("-c") || arg.starts_with("/p") || arg.starts_with("-p") {
        return Ok(());
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();

    let event_loop = EventLoop::new().unwrap();
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);

    let mut flux_app = FluxApp {
        runtime,
        window: None,
        gpu: None,
        app: None,
        start: std::time::Instant::now(),
        first_cursor: None,
        frames_shown: 0,
    };

    event_loop.run_app(&mut flux_app)?;
    Ok(())
}

impl ApplicationHandler for FluxApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let logical_size = winit::dpi::LogicalSize::new(1280, 800);

        #[cfg(target_os = "macos")]
        let window_attributes = Window::default_attributes()
            .with_title("Flux")
            .with_decorations(true)
            .with_resizable(true)
            .with_inner_size(logical_size)
            .with_title_hidden(true)
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true);

        // One borderless window spanning the bounding box of every monitor.
        #[cfg(not(target_os = "macos"))]
        let window_attributes = {
            let _ = logical_size;
            let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for m in event_loop.available_monitors() {
                let (pos, size) = (m.position(), m.size());
                x0 = x0.min(pos.x);
                y0 = y0.min(pos.y);
                x1 = x1.max(pos.x + size.width as i32);
                y1 = y1.max(pos.y + size.height as i32);
            }
            log::info!("Spanning monitors: {x0},{y0} to {x1},{y1}");
            Window::default_attributes()
                .with_title("Flux")
                .with_decorations(false)
                .with_visible(false)
                .with_resizable(false)
                .with_window_level(winit::window::WindowLevel::AlwaysOnTop)
                .with_position(winit::dpi::PhysicalPosition::new(x0, y0))
                .with_inner_size(winit::dpi::PhysicalSize::new((x1 - x0) as u32, (y1 - y0) as u32))
        };

        let window = Arc::new(event_loop.create_window(window_attributes).unwrap());

        let wgpu_instance = wgpu::Instance::default();
        let window_surface = wgpu_instance.create_surface(window.clone()).unwrap();
        let adapter =
            pollster::block_on(wgpu_instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&window_surface),
                apply_limit_buckets: false,
            }))
            .expect("Failed to find an appropriate adapter");

        let limits = adapter.limits(); // the GPU's own limits: the Pi 4 (V3D) has fewer than wgpu's defaults (4 color attachments, not 8)

        let caps = flux::BackendCaps {
            float32_filterable: adapter
                .features()
                .contains(wgpu::Features::FLOAT32_FILTERABLE),
        };
        log::info!("Backend caps: {:?}", caps);

        let mut features = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        if caps.float32_filterable {
            features |= wgpu::Features::FLOAT32_FILTERABLE;
        }

        let (device, command_queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: None,
                required_features: features,
                required_limits: limits,
                memory_hints: wgpu::MemoryHints::Performance,
                trace: wgpu::Trace::Off,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
            }))
            .expect("Failed to create device");

        let swapchain_capabilities = window_surface.get_capabilities(&adapter);
        let surface_output = get_preferred_surface_output(&swapchain_capabilities)
            .expect("Surface does not support a renderer-compatible color space");
        let display_hdr_info = window_surface.display_hdr_info(&adapter);
        log::info!(
            "Surface output: format={:?}, color_space={:?}, hdr={}, headroom={:?}",
            surface_output.format,
            surface_output.color_space,
            surface_output.color_space.is_hdr(),
            display_hdr_info.tone_map_headroom(),
        );
        log::debug!(
            "Surface format capabilities: {:?}",
            swapchain_capabilities.format_capabilities
        );

        let physical_size = window.inner_size();
        let scale_factor = window.scale_factor();
        let size = DisplaySize::from_physical(
            physical_size.width,
            physical_size.height,
            scale_factor,
            device.limits().max_texture_dimension_2d,
        );
        let initial_size = size.unwrap_or(DisplaySize::from_logical(1, 1, 1.0, 1).unwrap());
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_output.format,
            width: initial_size.physical_width,
            height: initial_size.physical_height,
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: swapchain_capabilities.alpha_modes[0],
            view_formats: vec![],
            color_space: surface_output.color_space,
        };

        if size.is_some() {
            window_surface.configure(&device, &config);
        }
        // the Pi 4's GPU can't keep up with the full simulation: half the fluid grid, fewer solver passes, fewer lines
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        let settings = Arc::new(Settings {
            fluid_size: 64,
            pressure_iterations: 8,
            diffusion_iterations: 2,
            // a 1024 px wide screen against a 1920 px one: lines ~1.9x bigger look the same on it
            grid_spacing: 30,
            line_width: 17.0,
            line_length: 850.0,
            ..Settings::default()
        });
        #[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
        let settings = Arc::new(Settings::default());
        let flux = Flux::new(
            &device,
            &command_queue,
            surface_output.format,
            initial_size.logical_width,
            initial_size.logical_height,
            initial_size.physical_width,
            initial_size.physical_height,
            caps,
            &Arc::clone(&settings),
        )
        .unwrap();

        window.set_cursor_visible(false);

        let (tx, rx) = mpsc::channel(32);

        // Take the runtime out temporarily to create the App
        let runtime = std::mem::replace(
            &mut self.runtime,
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );

        self.app = Some(App {
            runtime,
            tx,
            rx,
            flux,
            _settings: settings,
            color_image: Arc::new(Mutex::new(None)),
        });

        self.gpu = Some(GpuState {
            device,
            command_queue,
            window_surface,
            config,
            size,
            resize_pending: false,
            scale_factor,
        });

        self.window = Some(window);
        self.start = std::time::Instant::now();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let (Some(window), Some(gpu), Some(app)) =
            (self.window.as_ref(), self.gpu.as_mut(), self.app.as_mut())
        else {
            return;
        };

        if window_id != window.id() {
            return;
        }

        app.handle_pending_messages(&gpu.device, &gpu.command_queue);
        if !matches!(event, WindowEvent::RedrawRequested) {
            log::debug!("event at {:.2}s: {:?}", self.start.elapsed().as_secs_f64(), event);
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            // Ignore input for the first second: Windows sends stray mouse/key events as the window appears.
            WindowEvent::KeyboardInput { is_synthetic: false, .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::Touch(_)
                if self.start.elapsed().as_secs_f64() > 1.0 =>
            {
                event_loop.exit()
            }
            WindowEvent::CursorMoved { position, .. } if self.start.elapsed().as_secs_f64() > 1.0 => match self.first_cursor {
                None => self.first_cursor = Some((position.x, position.y)),
                Some((x, y)) if (position.x - x).abs() > 10.0 || (position.y - y).abs() > 10.0 => {
                    event_loop.exit()
                }
                _ => (),
            },
            WindowEvent::DroppedFile(path) => {
                let bytes = std::fs::read(path).unwrap();
                app.decode_image(bytes);
                window.request_redraw();
            }
            WindowEvent::Resized(_) => {
                gpu.resize_pending = true;
                gpu.scale_factor = window.scale_factor();
                window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                gpu.resize_pending = true;
                gpu.scale_factor = scale_factor;
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                gpu.resize_before_draw(window, &mut app.flux);
                if gpu.size.is_none() {
                    return;
                }
                let frame = match gpu.window_surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(frame)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
                    wgpu::CurrentSurfaceTexture::Timeout
                    | wgpu::CurrentSurfaceTexture::Occluded => {
                        window.request_redraw();
                        return;
                    }
                    wgpu::CurrentSurfaceTexture::Outdated => {
                        gpu.window_surface.configure(&gpu.device, &gpu.config);
                        window.request_redraw();
                        return;
                    }
                    status => panic!("Failed to acquire next swap chain texture: {status:?}"),
                };
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    gpu.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("flux:render"),
                        });

                app.flux.animate(
                    &gpu.device,
                    &gpu.command_queue,
                    &mut encoder,
                    &view,
                    None,
                    self.start.elapsed().as_secs_f64() * 1000.0,
                );

                gpu.command_queue.submit(Some(encoder.finish()));
                window.pre_present_notify();
                gpu.command_queue.present(frame);
                self.frames_shown += 1;
                if self.frames_shown == 2 {
                    window.set_visible(true);
                }
            }
            _ => (),
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let (Some(window), Some(gpu)) = (self.window.as_ref(), self.gpu.as_ref()) {
            // Fallback: if a hidden window never gets redraws, show it anyway after half a second.
            if self.frames_shown < 2 && self.start.elapsed().as_secs_f64() > 0.5 {
                self.frames_shown = 2;
                window.set_visible(true);
            }
            if gpu.size.is_some() || gpu.resize_pending {
                window.request_redraw();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SurfaceOutput {
    format: wgpu::TextureFormat,
    color_space: wgpu::SurfaceColorSpace,
}

fn get_preferred_surface_output(capabilities: &wgpu::SurfaceCapabilities) -> Option<SurfaceOutput> {
    // Flux's existing output values are sRGB-encoded. Prefer an encoded
    // extended-sRGB surface where available (Metal and some Vulkan drivers),
    // preserving the current appearance and values above SDR white.
    let encoded_hdr = SurfaceOutput {
        format: wgpu::TextureFormat::Rgba16Float,
        color_space: wgpu::SurfaceColorSpace::ExtendedSrgb,
    };
    if supports_surface_output(capabilities, encoded_hdr) {
        return Some(encoded_hdr);
    }

    // Linear scRGB and PQ/HLG need an explicit output conversion pass. Until
    // Flux has one, using those spaces would alter the existing colors.
    // Preserve the existing SDR output convention: non-sRGB formats contain an
    // sRGB-encoded signal, while *Srgb formats perform the encoding on store.
    // Every candidate is paired with an explicitly advertised color space.
    let sdr_formats = [
        wgpu::TextureFormat::Rgb10a2Unorm,
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ];
    sdr_formats.into_iter().find_map(|format| {
        let output = SurfaceOutput {
            format,
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };
        supports_surface_output(capabilities, output).then_some(output)
    })
}

fn supports_surface_output(
    capabilities: &wgpu::SurfaceCapabilities,
    output: SurfaceOutput,
) -> bool {
    capabilities
        .color_spaces(output.format)
        .contains(output.color_space.to_color_spaces().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities(
        formats: &[(wgpu::TextureFormat, wgpu::SurfaceColorSpaces)],
    ) -> wgpu::SurfaceCapabilities {
        wgpu::SurfaceCapabilities {
            formats: Vec::new(),
            format_capabilities: formats
                .iter()
                .map(|&(format, color_spaces)| wgpu::SurfaceFormatCapabilities {
                    format,
                    color_spaces,
                })
                .collect(),
            present_modes: Vec::new(),
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        }
    }

    #[test]
    fn falls_back_to_sdr_when_only_linear_hdr_is_advertised() {
        let capabilities = capabilities(&[
            (
                wgpu::TextureFormat::Bgra8Unorm,
                wgpu::SurfaceColorSpaces::SRGB,
            ),
            (
                wgpu::TextureFormat::Rgba16Float,
                wgpu::SurfaceColorSpaces::EXTENDED_SRGB_LINEAR,
            ),
        ]);

        assert_eq!(
            get_preferred_surface_output(&capabilities),
            Some(SurfaceOutput {
                format: wgpu::TextureFormat::Bgra8Unorm,
                color_space: wgpu::SurfaceColorSpace::Srgb,
            })
        );
    }

    #[test]
    fn prefers_encoded_hdr_without_changing_existing_colors() {
        let capabilities = capabilities(&[
            (
                wgpu::TextureFormat::Rgba16Float,
                wgpu::SurfaceColorSpaces::EXTENDED_SRGB,
            ),
            (
                wgpu::TextureFormat::Bgra8Unorm,
                wgpu::SurfaceColorSpaces::SRGB,
            ),
        ]);

        assert_eq!(
            get_preferred_surface_output(&capabilities),
            Some(SurfaceOutput {
                format: wgpu::TextureFormat::Rgba16Float,
                color_space: wgpu::SurfaceColorSpace::ExtendedSrgb,
            })
        );
    }

    #[test]
    fn falls_back_to_supported_sdr_pair() {
        let capabilities = capabilities(&[
            (
                wgpu::TextureFormat::Rgb10a2Unorm,
                wgpu::SurfaceColorSpaces::BT2100_PQ,
            ),
            (
                wgpu::TextureFormat::Bgra8Unorm,
                wgpu::SurfaceColorSpaces::SRGB,
            ),
        ]);

        assert_eq!(
            get_preferred_surface_output(&capabilities),
            Some(SurfaceOutput {
                format: wgpu::TextureFormat::Bgra8Unorm,
                color_space: wgpu::SurfaceColorSpace::Srgb,
            })
        );
    }
}
