//! The wave projectM plays: FXW1 packets from the sender every Flux follows (the newest one, by its FXM1 packets),
//! resampled to the 44.1 kHz projectM expects. A sender with no wave packets (the Android Flux Music apps send only
//! levels) gets one built from its bass / mid / treble / loudness, so projectM still moves to its beat.

#[allow(dead_code)] // Receiver / Reactor are for Flux; here only the sender choice
#[path = "../../flux-music/src/music.rs"]
mod music;

use std::collections::HashMap;
use std::net::{IpAddr, UdpSocket};
use std::time::Instant;

pub const OUT_RATE: f32 = 44_100.0;

pub struct Wave {
    sock: Option<UdpSocket>,
    sources: music::Sources,
    /// Each sender's samples since the last frame (only the winner's are played).
    pending: HashMap<IpAddr, (u32, Vec<i16>)>,
    /// When each sender last sent a wave packet.
    wave_seen: HashMap<IpAddr, Instant>,
    resampler: Resampler,
    synth: Synth,
    last_poll: Instant,
}

impl Wave {
    pub fn new() -> Self {
        Wave {
            sock: bind(),
            sources: music::Sources::default(),
            pending: HashMap::new(),
            wave_seen: HashMap::new(),
            resampler: Resampler::default(),
            synth: Synth::default(),
            last_poll: Instant::now(),
        }
    }

    /// Drains the socket; returns the winner's new samples at OUT_RATE (empty in silence).
    pub fn poll(&mut self) -> Vec<f32> {
        let mut buf = [0u8; 4096];
        let now = Instant::now();
        while let Some(Ok((n, from))) = self.sock.as_ref().map(|s| s.recv_from(&mut buf)) {
            let p = &buf[..n];
            if let Some(l) = music::parse(p) {
                self.sources.add(from.ip(), l, now);
            } else if let Some((rate, s)) = parse_wave(p) {
                self.wave_seen.insert(from.ip(), now);
                let e = self.pending.entry(from.ip()).or_insert((rate, Vec::new()));
                e.0 = rate;
                e.1.extend(s);
            }
        }
        let dt = now.duration_since(self.last_poll).as_secs_f32().min(0.1);
        self.last_poll = now;
        let winner = self.sources.winner(now);
        let levels = self.sources.pick(now);
        let mut out = Vec::new();
        match winner {
            Some(ip) if self.wave_seen.get(&ip).is_some_and(|t| now.duration_since(*t).as_secs_f32() < 1.0) => {
                if let Some((rate, s)) = self.pending.remove(&ip) {
                    self.resampler.run(&s, rate as f32, &mut out);
                }
            }
            Some(_) => self.synth.run(levels.unwrap_or([0.0; 4]), (dt * OUT_RATE) as usize, &mut out),
            None => (),
        }
        self.pending.clear();
        out
    }
}

fn bind() -> Option<UdpSocket> {
    music::bind_shared()
}

/// FXW1: magic, sample rate (LE u32), mono LE i16 samples.
pub fn parse_wave(p: &[u8]) -> Option<(u32, impl Iterator<Item = i16> + '_)> {
    if p.len() < 10 || &p[..4] != b"FXW1" {
        return None;
    }
    let rate = u32::from_le_bytes(p[4..8].try_into().unwrap());
    (8_000..=96_000).contains(&rate).then(|| (rate, p[8..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]))))
}

/// A wave from levels only: a 55 Hz kick-like tone for the bass, a 700 Hz tone for the mids, hiss for the treble.
#[derive(Default)]
pub struct Synth {
    t: f64,
    noise: u32,
}

impl Synth {
    pub fn run(&mut self, l: [f32; 4], n: usize, out: &mut Vec<f32>) {
        let [bass, mid, treble, loud] = l;
        for _ in 0..n {
            self.t += 1.0 / OUT_RATE as f64;
            self.noise = self.noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = (self.noise >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
            let tau = std::f64::consts::TAU;
            let v = 0.9 * bass * (tau * 55.0 * self.t).sin() as f32
                + 0.4 * mid * (tau * 700.0 * self.t).sin() as f32
                + 0.25 * treble * hiss;
            out.push(v * (0.4 + 0.6 * loud));
        }
    }
}

/// Linear interpolation, keeping its place across packets.
#[derive(Default)]
pub struct Resampler {
    prev: f32,
    t: f32,
}

impl Resampler {
    pub fn run(&mut self, input: &[i16], rate: f32, out: &mut Vec<f32>) {
        let f: Vec<f32> = input.iter().map(|&v| v as f32 / 32768.0).collect();
        self.run_f32(&f, rate, out);
    }

    pub fn run_f32(&mut self, input: &[f32], rate: f32, out: &mut Vec<f32>) {
        let step = rate / OUT_RATE;
        for &cur in input {
            while self.t < 1.0 {
                out.push(self.prev + (cur - self.prev) * self.t);
                self.t += step;
            }
            self.t -= 1.0;
            self.prev = cur;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_packets_parse_and_resample_to_44k() {
        let mut p = b"FXW1".to_vec();
        p.extend_from_slice(&24_000u32.to_le_bytes());
        (0..400).for_each(|i: i16| p.extend_from_slice(&(i * 10).to_le_bytes()));
        let (rate, s) = parse_wave(&p).unwrap();
        let s: Vec<i16> = s.collect();
        assert_eq!((rate, s.len(), s[399]), (24_000, 400, 3990));
        assert!(parse_wave(b"FXM1\0\0\0\0\0\0\0\0").is_none());
        let (mut r, mut out) = (Resampler::default(), Vec::new());
        for _ in 0..60 {
            r.run(&s, 24_000.0, &mut out); // one second of packets
        }
        assert!((out.len() as f32 - OUT_RATE).abs() < 2.0, "{}", out.len());
    }

    #[test]
    fn levels_only_make_a_wave_that_follows_the_bass() {
        let (mut s, mut quiet, mut loud) = (Synth::default(), Vec::new(), Vec::new());
        s.run([0.05, 0.1, 0.1, 0.2], 4410, &mut quiet);
        s.run([1.0, 0.1, 0.1, 0.9], 4410, &mut loud);
        let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
        assert_eq!(quiet.len(), 4410);
        assert!(rms(&loud) > 4.0 * rms(&quiet), "{} {}", rms(&loud), rms(&quiet));
    }
}
