//! What this PC itself plays (loopback of the default output, every app), so projectM follows the PC's own sound
//! first; when the PC is quiet it follows the network wave instead (wave.rs).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: usize = 48_000;

#[derive(Default)]
struct Shared {
    samples: VecDeque<f32>, // mono at RATE, not yet given to projectM
    last_sound: Option<Instant>,
}

pub struct Local(Arc<Mutex<Shared>>, crate::wave::Resampler);

impl Local {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let s = shared.clone();
        std::thread::Builder::new()
            .name("loopback".into())
            .spawn(move || loop {
                if let Err(e) = capture(&s) {
                    log::warn!("loopback: {e}; again in 2 s");
                }
                std::thread::sleep(Duration::from_secs(2));
            })
            .ok();
        Local(shared, crate::wave::Resampler::default())
    }

    /// The PC's new samples at 44.1 kHz while it has played something in the last second, else None.
    pub fn take(&mut self) -> Option<Vec<f32>> {
        let mut s = self.0.lock().ok()?;
        let fresh = s.last_sound.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        let mut chunk: Vec<f32> = s.samples.drain(..).collect();
        drop(s);
        if !fresh {
            return None;
        }
        let skip = chunk.len().saturating_sub(RATE / 5);
        chunk.drain(..skip); // never more than 0.2 s behind
        let mut out = Vec::with_capacity(chunk.len());
        self.1.run_f32(&chunk, RATE as f32, &mut out);
        Some(out)
    }
}

/// Captures the default output until an error, or for 30 s of silence (then the default device is looked up again,
/// in case it changed).
fn capture(shared: &Mutex<Shared>) -> Result<(), Box<dyn std::error::Error>> {
    use wasapi::*;
    let _ = initialize_mta();
    let device = DeviceEnumerator::new()?.get_default_device(Direction::Render)?;
    let mut client = device.get_iaudioclient()?;
    let format = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
    client.initialize_client(&format, Direction::Capture, StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: 200_000 }, None)?;
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;
    log::info!("loopback: listening to the default output");
    let mut bytes: VecDeque<u8> = VecDeque::new();
    let mut quiet_since = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(10));
        while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
            capture.read_from_device_to_deque(&mut bytes)?;
        }
        let mut mono = Vec::with_capacity(bytes.len() / 8);
        let mut sq = 0.0f32;
        while bytes.len() >= 8 {
            let mut f = [0u8; 8];
            f.iter_mut().for_each(|b| *b = bytes.pop_front().unwrap());
            let v = 0.5 * (f32::from_le_bytes(f[..4].try_into().unwrap()) + f32::from_le_bytes(f[4..].try_into().unwrap()));
            sq += v * v;
            mono.push(v);
        }
        if mono.is_empty() {
            continue;
        }
        let loud = (sq / mono.len() as f32).sqrt() > 1e-4;
        let mut s = shared.lock().map_err(|_| "lock")?;
        if loud {
            s.last_sound = Some(Instant::now());
            quiet_since = Instant::now();
        }
        s.samples.extend(mono);
        let extra = s.samples.len().saturating_sub(RATE);
        s.samples.drain(..extra); // nobody drawing (minimised): keep only the last second
        drop(s);
        if !loud && quiet_since.elapsed() > Duration::from_secs(30) {
            return Ok(());
        }
    }
}
