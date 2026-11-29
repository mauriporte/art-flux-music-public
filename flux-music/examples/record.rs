//! Calm Flux as PNG frames, no window: for GIFs on small screens (the ESP32 BOX, 320x240).
//!   cargo run --release -p flux-music --example record -- OUT_DIR [WxH] [SECONDS]
//! Settles for 5 s, then keeps every 4th frame of 60 fps (15 fps).

use std::sync::Arc;

use flux::{display_size::DisplaySize, Flux, Settings};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = std::path::PathBuf::from(args.get(1).expect("OUT_DIR"));
    let (w, h) = args.get(2).and_then(|s| s.split_once('x')).map_or((320, 240), |(a, b)| (a.parse().unwrap(), b.parse().unwrap()));
    let secs: u32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(8);
    std::fs::create_dir_all(&out).unwrap();

    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("adapter");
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
    .expect("device");

    let format = wgpu::TextureFormat::Rgba8Unorm;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("frame"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let row = (w * 4).div_ceil(256) * 256; // copies need 256-byte rows
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (row * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let d = DisplaySize::from_physical(w, h, 1.0, device.limits().max_texture_dimension_2d).unwrap();
    let mut flux = Flux::new(&device, &queue, format, d.logical_width, d.logical_height, d.physical_width, d.physical_height, caps, &Arc::new(Settings::default())).unwrap();

    let (settle, keep) = (5 * 60, secs * 15);
    let mut kept = 0;
    for frame in 0.. {
        let mut enc = device.create_command_encoder(&Default::default());
        flux.animate(&device, &queue, &mut enc, &view, None, frame as f64 * 1000.0 / 60.0);
        let save = frame >= settle && frame % 4 == 0;
        if save {
            enc.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
        }
        queue.submit(Some(enc.finish()));
        if !save {
            continue;
        }
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| ());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = slice.get_mapped_range().expect("mapped");
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            px.extend_from_slice(&data[(y * row) as usize..(y * row + w * 4) as usize]);
        }
        drop(data);
        buf.unmap();
        kept += 1;
        image::RgbaImage::from_raw(w, h, px).unwrap().save(out.join(format!("{kept:04}.png"))).unwrap();
        if kept >= keep {
            break;
        }
    }
    println!("{kept} frames in {}", out.display());
}
