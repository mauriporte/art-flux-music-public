//! Levels from every Flux Music sender (UDP) eased into Flux's three music knobs. With several senders (the PC's
//! listener, a Raspberry Pi's, Android devices), the one that started playing last wins.

use std::collections::HashMap;
use std::net::{IpAddr, UdpSocket};
use std::time::{Duration, Instant};

pub const PORT: u16 = 47777;
const MAGIC: &[u8; 4] = b"FXM1";
/// With no packets for this long, Flux eases back to calm.
const TIMEOUT: Duration = Duration::from_secs(2);
/// A sender quiet this long gives way to one still playing.
const FRESH: Duration = Duration::from_millis(500);
/// A sender back after this long counts as starting again.
const GAP: Duration = Duration::from_secs(1);

struct Src {
    started: Instant,
    last: Instant,
    levels: [f32; 4], // bass, mid, treble, loudness
}

/// Every sender seen, by address; `pick` follows the one that started playing last.
#[derive(Default)]
pub struct Sources(HashMap<IpAddr, Src>);

impl Sources {
    pub fn add(&mut self, from: IpAddr, levels: [f32; 4], now: Instant) {
        match self.0.get_mut(&from) {
            Some(s) if now.duration_since(s.last) <= GAP => (s.last, s.levels) = (now, levels),
            _ => drop(self.0.insert(from, Src { started: now, last: now, levels })),
        }
    }

    pub fn pick(&mut self, now: Instant) -> Option<[f32; 4]> {
        self.winner(now).map(|ip| self.0[&ip].levels)
    }

    /// The sender to follow (projectM takes its wave packets from it).
    pub fn winner(&mut self, now: Instant) -> Option<IpAddr> {
        self.0.retain(|_, s| now.duration_since(s.last) < TIMEOUT);
        let fresh = self.0.iter().filter(|(_, s)| now.duration_since(s.last) < FRESH).max_by_key(|(_, s)| s.started);
        fresh.or_else(|| self.0.iter().max_by_key(|(_, s)| s.started)).map(|(ip, _)| *ip)
    }
}

pub struct Receiver {
    sock: Option<UdpSocket>,
    sources: Sources,
}

impl Receiver {
    pub fn new() -> Self {
        Self::from_socket(bind_shared())
    }

    /// A non-blocking socket bound elsewhere (the macOS screensaver binds with port reuse).
    pub fn from_socket(sock: Option<UdpSocket>) -> Self {
        Receiver { sock, sources: Sources::default() }
    }

    /// Drains the socket and returns the newest levels, or None when the music has gone quiet.
    pub fn poll(&mut self) -> Option<[f32; 4]> {
        let mut buf = [0u8; 64];
        while let Some(Ok((n, from))) = self.sock.as_ref().map(|s| s.recv_from(&mut buf)) {
            if let Some(l) = parse(&buf[..n]) {
                self.sources.add(from.ip(), l, Instant::now());
            }
        }
        self.sources.pick(Instant::now())
    }
}

/// UDP PORT with address (and, off Windows, port) reuse, so Flux Music and projectM can listen on one machine together.
pub fn bind_shared() -> Option<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    let _ = s.set_reuse_address(true);
    #[cfg(unix)]
    let _ = s.set_reuse_port(true);
    let addr: std::net::SocketAddr = ([0, 0, 0, 0], PORT).into();
    if let Err(e) = s.bind(&addr.into()) {
        log::error!("music: cannot listen on UDP {PORT}: {e}");
        return None;
    }
    s.set_nonblocking(true).ok()?;
    Some(s.into())
}

pub fn parse(pkt: &[u8]) -> Option<[f32; 4]> {
    if pkt.len() < 20 || &pkt[..4] != MAGIC {
        return None;
    }
    let f = |i: usize| f32::from_le_bytes(pkt[4 + 4 * i..8 + 4 * i].try_into().unwrap()).clamp(0.0, 1.0);
    let l = [f(0), f(1), f(2), f(3)];
    l.iter().all(|v| v.is_finite()).then_some(l)
}

/// Push (bass), drift (mids) and brightness (treble / loudness); all 1.0 is calm Flux.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Knobs {
    pub push: f32,
    pub drift: f32,
    pub brightness: f32,
}

pub const CALM: Knobs = Knobs { push: 1.0, drift: 1.0, brightness: 1.0 };

/// Turns levels into knobs. The bass rules the motion: its level and its beats (bass above its own
/// last-second average) push the fluid. No flashes: brightness only follows loudness, slowly and gently.
pub struct Reactor {
    avg: [f32; 4],
    pub knobs: Knobs,
    /// The current explosion: centre (x, y) in 0..1 and strength (0 = none).
    pub burst: (f32, f32, f32),
    cooldown: f32,
    seed: u32,
}

/// Strength of a full-power explosion (Flux's own noise peaks around 1).
const BURST: f32 = 30.0;

impl Reactor {
    pub fn new() -> Self {
        Reactor { avg: [0.0; 4], knobs: CALM, burst: (0.5, 0.5, 0.0), cooldown: 0.0, seed: 0x9e3779b9 }
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }

    pub fn step(&mut self, levels: Option<[f32; 4]>, dt: f32) -> Knobs {
        let target = match levels {
            None => CALM,
            Some(l) => {
                let a = 1.0 - (-dt / 1.0).exp();
                let mut beat = [0.0; 4];
                for i in 0..4 {
                    self.avg[i] += (l[i] - self.avg[i]) * a;
                    beat[i] = ((l[i] - self.avg[i]) * 3.0).clamp(0.0, 1.0);
                }
                // Explosions: only kicks well above the last second, at least 0.3 s apart.
                self.cooldown -= dt;
                if beat[0] > 0.6 && self.cooldown <= 0.0 {
                    self.cooldown = 0.3;
                    let (x, y) = (0.2 + 0.6 * self.random(), 0.2 + 0.6 * self.random());
                    self.burst = (x, y, BURST * beat[0]);
                }
                let [bass, mid, _treble, loud] = l;
                Knobs {
                    push: 1.0 + 2.5 * bass + 5.0 * beat[0],
                    drift: 1.0 + 1.5 * bass + 1.5 * mid,
                    brightness: 0.85 + 0.3 * loud,
                }
            }
        };
        // Quick with music (follows the beat), slow when it stops (a gentle return to calm).
        self.burst.2 *= (-dt / 0.15).exp();
        if self.burst.2 < 0.05 {
            self.burst.2 = 0.0;
        }
        let ease = |tau: f32| 1.0 - (-dt / if levels.is_some() { tau } else { 1.5 }).exp();
        let (k, slow) = (ease(0.05), ease(0.8)); // brightness drifts over ~1 s, never on the beat
        let c = self.knobs;
        self.knobs = Knobs {
            push: c.push + (target.push - c.push) * k,
            drift: c.drift + (target.drift - c.drift) * k,
            brightness: c.brightness + (target.brightness - c.brightness) * slow,
        };
        self.knobs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sender_that_started_last_wins() {
        let (pc, tv): (IpAddr, IpAddr) = ("10.0.0.2".parse().unwrap(), "10.0.0.40".parse().unwrap());
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut s = Sources::default();
        s.add(pc, [0.1; 4], at(0));
        assert_eq!(s.pick(at(10)), Some([0.1; 4]));
        // The TV starts while the PC still plays: the TV wins, and keeps winning.
        for ms in (100..3000).step_by(50) {
            s.add(pc, [0.1; 4], at(ms));
            s.add(tv, [0.9; 4], at(ms + 1));
            assert_eq!(s.pick(at(ms + 2)), Some([0.9; 4]));
        }
        // The TV stops: after a short wait the PC takes over again, without a calm gap.
        s.add(pc, [0.1; 4], at(3200));
        assert_eq!(s.pick(at(3200)), Some([0.9; 4]));
        s.add(pc, [0.1; 4], at(3600));
        assert_eq!(s.pick(at(3600)), Some([0.1; 4]));
        // Everyone quiet for TIMEOUT: calm Flux.
        assert_eq!(s.pick(at(6000)), None);
    }

    #[test]
    fn parses_listener_packets_only() {
        let mut pkt = MAGIC.to_vec();
        [1.0f32, 0.5, 0.25, 2.0].iter().for_each(|v| pkt.extend_from_slice(&v.to_le_bytes()));
        assert_eq!(parse(&pkt), Some([1.0, 0.5, 0.25, 1.0]));
        assert_eq!(parse(&pkt[..19]), None);
        assert_eq!(parse(b"XXXX0000000000000000"), None);
    }

    #[test]
    fn kicks_push_and_silence_eases_back_to_calm() {
        let mut r = Reactor::new();
        for _ in 0..60 {
            r.step(Some([0.2, 0.3, 0.2, 0.3]), 1.0 / 60.0);
        }
        let steady = r.knobs;
        for _ in 0..4 {
            r.step(Some([1.0, 0.3, 0.2, 0.8]), 1.0 / 60.0); // a kick
        }
        assert!(r.knobs.push > steady.push + 2.0, "{steady:?} {:?}", r.knobs);
        assert!(r.burst.2 > 10.0, "a kick explodes: {:?}", r.burst);
        assert!(r.knobs.brightness - steady.brightness < 0.05, "no flash on a kick: {steady:?} {:?}", r.knobs);
        let mut k = r.knobs;
        for _ in 0..600 {
            k = r.step(None, 1.0 / 60.0); // 10 s
        }
        assert_eq!(r.burst.2, 0.0);
        assert!((k.push - 1.0).abs() < 0.01 && (k.drift - 1.0).abs() < 0.01 && (k.brightness - 1.0).abs() < 0.01);
    }
}
