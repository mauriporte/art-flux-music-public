// flux-listener: on Windows hears only Spotify (process loopback on Spotify.exe's process tree), on Linux whatever the
// default output plays (its PipeWire/PulseAudio monitor, through parec); turns it into bass / mid / treble / loudness
// levels 60 times a second and broadcasts them on the LAN for every Flux client.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::collections::VecDeque;
use std::net::UdpSocket;
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: usize = 48_000;
const FFT_SIZE: usize = 2048; // 23 Hz bins: enough to split the bass off
const HOP: usize = RATE / 60; // one packet per 1/60 s of audio
const PORT: u16 = 47777;
/// Packet: magic, then bass, mid, treble, loudness as little-endian f32 in 0..1.
pub const MAGIC: &[u8; 4] = b"FXM1";
/// Wave packet (for projectM, which needs the sound itself): magic, sample rate as LE u32, then the hop's mono
/// samples as LE i16, sent right after each FXM1 packet. Flux receivers ignore it (other magic).
pub const WAVE_MAGIC: &[u8; 4] = b"FXW1";
const WAVE_RATE: usize = RATE / 2; // 24 kHz: 400 samples (800 bytes) per packet, about 48 KB/s

/// Band levels for one FFT window. Adaptive gain keeps them in 0..1 at any Spotify volume.
pub struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    peaks: [f32; 4],
    env: [f32; 4],
}

impl Analyzer {
    pub fn new() -> Self {
        let window = (0..FFT_SIZE)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT_SIZE as f32).cos())
            .collect();
        Analyzer { fft: FftPlanner::new().plan_fft_forward(FFT_SIZE), window, peaks: [1e-3; 4], env: [0.0; 4] }
    }

    /// `mono` holds the last FFT_SIZE samples; `rms` is the loudness of the newest hop.
    pub fn levels(&mut self, mono: &[f32], rms: f32) -> [f32; 4] {
        let mut buf: Vec<Complex<f32>> =
            mono.iter().zip(&self.window).map(|(s, w)| Complex::new(s * w, 0.0)).collect();
        self.fft.process(&mut buf);
        let hz = RATE as f32 / FFT_SIZE as f32;
        let band = |lo: f32, hi: f32| -> f32 {
            let (a, b) = ((lo / hz) as usize, ((hi / hz) as usize).min(FFT_SIZE / 2));
            (buf[a..b].iter().map(|c| c.norm_sqr()).sum::<f32>() / (b - a) as f32).sqrt()
        };
        let raw = [band(20.0, 250.0), band(250.0, 4000.0), band(4000.0, 16000.0), rms];
        for i in 0..4 {
            // shortcut: peak-following gain (falls ~60% in 30 s); a quiet intro after a loud song reads low for a while.
            self.peaks[i] = raw[i].max(self.peaks[i] * 0.9995).max(1e-4);
            let norm = (raw[i] / self.peaks[i]).clamp(0.0, 1.0);
            let k = if norm > self.env[i] { 0.6 } else { 0.15 }; // fast attack, slower release
            self.env[i] += (norm - self.env[i]) * k;
        }
        self.env
    }
}

/// Mono samples in, levels out: one set per HOP while there is sound, none after a second of silence.
pub struct Feeder {
    analyzer: Analyzer,
    mono: VecDeque<f32>,
    pending: usize,
    hop_sq: f32,
    last_sound: Instant,
    /// This hop's samples at WAVE_RATE, for the wave packet.
    wave: Vec<i16>,
    half: Option<f32>,
}

impl Feeder {
    pub fn new() -> Self {
        let mono = VecDeque::from(vec![0.0; FFT_SIZE]);
        Feeder { analyzer: Analyzer::new(), mono, pending: 0, hop_sq: 0.0, last_sound: Instant::now() - Duration::from_secs(10), wave: Vec::with_capacity(HOP / 2), half: None }
    }

    pub fn push(&mut self, s: f32) -> Option<[f32; 4]> {
        if self.pending == 0 {
            self.wave.clear(); // the last hop's wave has been sent (or skipped in silence)
        }
        self.mono.pop_front();
        self.mono.push_back(s);
        self.hop_sq += s * s;
        self.pending += 1;
        match self.half.take() {
            None => self.half = Some(s),
            Some(a) => self.wave.push((((a + s) * 0.5).clamp(-1.0, 1.0) * 32767.0) as i16), // 48 → 24 kHz
        }
        if self.pending < HOP {
            return None;
        }
        let rms = (self.hop_sq / HOP as f32).sqrt();
        (self.pending, self.hop_sq) = (0, 0.0);
        if rms > 1e-4 {
            self.last_sound = Instant::now();
        }
        let levels = self.analyzer.levels(self.mono.make_contiguous(), rms);
        // Paused or silent for a second: stop sending, so the clients ease back to calm Flux.
        (self.last_sound.elapsed() < Duration::from_secs(1)).then_some(levels)
    }
}

/// The last hop's FXW1 wave packet.
pub fn wave_packet(wave: &[i16]) -> Vec<u8> {
    let mut pkt = WAVE_MAGIC.to_vec();
    pkt.extend_from_slice(&(WAVE_RATE as u32).to_le_bytes());
    wave.iter().for_each(|v| pkt.extend_from_slice(&v.to_le_bytes()));
    pkt
}

fn send(sock: &UdpSocket, targets: &[String], levels: [f32; 4], wave: &[i16], last_print: &mut Instant) {
    let mut pkt = MAGIC.to_vec();
    levels.iter().for_each(|l| pkt.extend_from_slice(&l.to_le_bytes()));
    let wpkt = wave_packet(wave);
    for t in targets {
        let _ = sock.send_to(&pkt, t);
        let _ = sock.send_to(&wpkt, t);
    }
    if last_print.elapsed() > Duration::from_secs(1) {
        *last_print = Instant::now();
        eprintln!("bass {:.2} mid {:.2} treble {:.2} loud {:.2}", levels[0], levels[1], levels[2], levels[3]);
    }
}

/// --to <host:port> (repeatable) replaces the default targets.
fn targets(args: &[String]) -> Vec<String> {
    let t: Vec<String> = args.windows(2).filter(|w| w[0] == "--to").map(|w| w[1].clone()).collect();
    // The subnet broadcast reaches the LAN; loopback reaches the Flux on this machine.
    if t.is_empty() { vec![format!("255.255.255.255:{PORT}"), format!("127.0.0.1:{PORT}")] } else { t }
}

#[cfg(windows)]
fn find_root_process(name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    let mut procs = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap as isize == -1 {
            return None;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            procs.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..len])));
            ok = Process32NextW(snap, &mut e);
        }
        windows_sys::Win32::Foundation::CloseHandle(snap);
    }
    let named: Vec<_> = procs.iter().filter(|p| p.2.eq_ignore_ascii_case(name)).collect();
    // The tree root: the Spotify.exe whose parent is not another Spotify.exe.
    named.iter().find(|p| !named.iter().any(|q| q.0 == p.1)).map(|p| p.0)
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return false;
        }
        let alive = WaitForSingleObject(h, 0) == windows_sys::Win32::Foundation::WAIT_TIMEOUT;
        windows_sys::Win32::Foundation::CloseHandle(h);
        alive
    }
}

/// Captures one Spotify process tree until it exits or capture fails.
#[cfg(windows)]
fn capture(pid: u32, sock: &UdpSocket, targets: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use wasapi::*;
    let format = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
    let mut client = AudioClient::new_application_loopback_client(pid, true)?;
    client.initialize_client(
        &format,
        Direction::Capture,
        StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 },
        None,
    )?;
    let event = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;
    eprintln!("capturing Spotify process tree {pid}");

    let mut feeder = Feeder::new();
    let mut bytes: VecDeque<u8> = VecDeque::new();
    let (mut last_check, mut last_print) = (Instant::now(), Instant::now());
    loop {
        if event.wait_for_event(200).is_ok() {
            while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
                capture.read_from_device_to_deque(&mut bytes)?;
            }
        }
        while bytes.len() >= 8 {
            let mut f = [0u8; 8];
            f.iter_mut().for_each(|b| *b = bytes.pop_front().unwrap());
            let s = 0.5 * (f32::from_le_bytes(f[..4].try_into().unwrap()) + f32::from_le_bytes(f[4..].try_into().unwrap()));
            if let Some(levels) = feeder.push(s) {
                send(sock, targets, levels, &feeder.wave, &mut last_print);
            }
        }
        if last_check.elapsed() > Duration::from_secs(2) {
            last_check = Instant::now();
            if !process_alive(pid) {
                eprintln!("Spotify {pid} exited");
                return Ok(());
            }
        }
    }
}

#[cfg(windows)]
fn main() {
    // --to <host:port> (repeatable) replaces the default targets; --process <exe> picks another app.
    let args: Vec<String> = std::env::args().collect();
    let targets = targets(&args);
    let exe = args.windows(2).find(|w| w[0] == "--process").map_or("Spotify.exe".into(), |w| w[1].clone());

    let sock = UdpSocket::bind("0.0.0.0:0").expect("udp socket");
    sock.set_broadcast(true).expect("broadcast");
    wasapi::initialize_mta().ok().expect("COM init");
    eprintln!("flux-listener: {exe} -> {targets:?}");
    loop {
        match find_root_process(&exe) {
            Some(pid) => {
                if let Err(e) = capture(pid, &sock, &targets) {
                    eprintln!("capture of {pid} failed: {e}");
                }
            }
            None => (),
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

#[cfg(not(windows))]
fn main() {
    use std::io::Read;
    let targets = targets(&std::env::args().collect::<Vec<_>>());
    let sock = UdpSocket::bind("0.0.0.0:0").expect("udp socket");
    sock.set_broadcast(true).expect("broadcast");
    eprintln!("flux-listener: the default output's monitor -> {targets:?}");
    loop {
        // parec works on PulseAudio and on PipeWire (pipewire-pulse); it follows the default output as it changes.
        let child = std::process::Command::new("parec")
            .args(["-d", "@DEFAULT_MONITOR@", "--format=float32le", "--rate=48000", "--channels=2", "--latency-msec=20"])
            .stdout(std::process::Stdio::piped())
            .spawn();
        match child {
            Ok(mut c) => {
                let mut out = c.stdout.take().unwrap();
                let (mut feeder, mut last_print, mut f) = (Feeder::new(), Instant::now(), [0u8; 8]);
                while out.read_exact(&mut f).is_ok() {
                    let s = 0.5 * (f32::from_le_bytes(f[..4].try_into().unwrap()) + f32::from_le_bytes(f[4..].try_into().unwrap()));
                    if let Some(levels) = feeder.push(s) {
                        send(&sock, &targets, levels, &feeder.wave, &mut last_print);
                    }
                }
                let _ = c.kill();
                let _ = c.wait();
                eprintln!("parec stopped; again in 2 s");
            }
            Err(e) => eprintln!("can't run parec ({e}); again in 2 s"),
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32) -> Vec<f32> {
        (0..FFT_SIZE).map(|i| (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin()).collect()
    }

    #[test]
    fn feeder_sends_while_there_is_sound_only() {
        let mut f = Feeder::new();
        assert_eq!((0..HOP * 3).filter_map(|_| f.push(0.0)).count(), 0);
        assert_eq!((0..HOP * 3).filter_map(|i| f.push((i as f32 * 0.05).sin())).count(), 3);
    }

    #[test]
    fn each_hop_carries_its_wave_at_24_khz() {
        let mut f = Feeder::new();
        for i in 0..HOP * 2 {
            if f.push((i as f32 * 0.05).sin() * 0.5).is_some() {
                assert_eq!(f.wave.len(), HOP / 2);
                let p = wave_packet(&f.wave);
                assert_eq!((&p[..4], p.len()), (&WAVE_MAGIC[..], 8 + HOP));
                assert_eq!(u32::from_le_bytes(p[4..8].try_into().unwrap()), 24_000);
            }
        }
    }

    #[test]
    fn bands_follow_the_tone() {
        // Each band normalises to its own peak, so feed a mix first, then check which band a pure tone lights.
        let mut a = Analyzer::new();
        let mix: Vec<f32> = tone(80.0).iter().zip(tone(1000.0)).zip(tone(8000.0)).map(|((x, y), z)| x + y + z).collect();
        for _ in 0..30 {
            a.levels(&mix, 0.5);
        }
        let mut l = [0.0; 4];
        for _ in 0..30 {
            l = a.levels(&tone(80.0), 0.5);
        }
        assert!(l[0] > 0.5 && l[1] < 0.2 && l[2] < 0.2, "bass tone: {l:?}");
        for _ in 0..30 {
            l = a.levels(&tone(8000.0), 0.5);
        }
        assert!(l[2] > 0.5 && l[0] < 0.2 && l[1] < 0.2, "treble tone: {l:?}");
    }
}
