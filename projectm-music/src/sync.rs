//! Follow mode: every projectM announces the preset it shows
//! (UDP broadcast on 47779: "FXP1", its random instance id, group, preset, locked), and one switched to follow
//! shows the same preset, and the same lock, as whichever other projectM changed last.

use std::net::UdpSocket;

pub const PORT: u16 = 47779;

#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub group: String,
    pub preset: String,
    pub locked: bool,
}

pub struct Sync {
    sock: Option<UdpSocket>,
    id: u32,
    /// Another projectM (just opened, following) asked what this one shows.
    pub asked: bool,
    /// The visual a leading device just opened ("projectm" or "flux_music"), for followers to switch to.
    pub app: Option<String>,
}

impl Sync {
    pub fn new(id: u32) -> Self {
        use socket2::{Domain, Protocol, Socket, Type};
        let sock = (|| {
            let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
            let _ = s.set_reuse_address(true);
            #[cfg(unix)]
            let _ = s.set_reuse_port(true);
            let addr: std::net::SocketAddr = ([0, 0, 0, 0], PORT).into();
            s.bind(&addr.into()).ok()?;
            s.set_broadcast(true).ok()?;
            s.set_nonblocking(true).ok()?;
            Some(UdpSocket::from(s))
        })();
        Sync { sock, id, asked: false, app: None }
    }

    /// Tells every projectM what this one shows now.
    pub fn announce(&self, s: &Shown) {
        let pkt = encode(self.id, s);
        if let Some(sock) = &self.sock {
            let _ = sock.send_to(pkt.as_bytes(), ("255.255.255.255", PORT));
        }
    }

    /// "This device now shows <app>" (FXA1): followers close their other visual and open this one.
    pub fn announce_app(&self, app: &str) {
        if let Some(sock) = &self.sock {
            let _ = sock.send_to(format!("FXA1\n{}\n{app}", self.id).as_bytes(), ("255.255.255.255", PORT));
        }
    }

    /// A follower that just opened asks "what are you showing?" ("FXQ1", id); projectMs that lead answer with an
    /// announcement, so it starts on what the others show instead of waiting for their next change.
    pub fn ask(&self) {
        if let Some(sock) = &self.sock {
            let _ = sock.send_to(format!("FXQ1\n{}", self.id).as_bytes(), ("255.255.255.255", PORT));
        }
    }

    /// The newest announcement from another projectM since the last call (and notes questions in [asked]).
    pub fn poll(&mut self) -> Option<Shown> {
        let mut buf = [0u8; 1024];
        let mut last = None;
        while let Some(Ok(n)) = self.sock.as_ref().map(|s| s.recv(&mut buf)) {
            let p = &buf[..n];
            if let Some((id, s)) = decode(p) {
                if id != self.id {
                    last = Some(s);
                }
            } else if let Some(app) = std::str::from_utf8(p).ok().and_then(|t| {
                let mut l = t.split('\n');
                (l.next()? == "FXA1" && l.next()?.parse::<u32>().ok()? != self.id).then(|| l.next().map(str::to_string))?
            }) {
                self.app = Some(app);
            } else if p.starts_with(b"FXQ1\n") && std::str::from_utf8(&p[5..]).ok().and_then(|t| t.trim().parse::<u32>().ok()) != Some(self.id) {
                self.asked = true;
            }
        }
        last
    }
}

pub fn encode(id: u32, s: &Shown) -> String {
    format!("FXP1\n{id}\n{}\n{}\n{}", s.group, s.preset, s.locked as u8)
}

pub fn decode(p: &[u8]) -> Option<(u32, Shown)> {
    let t = std::str::from_utf8(p).ok()?;
    let mut l = t.split('\n');
    (l.next()? == "FXP1").then_some(())?;
    let id = l.next()?.parse().ok()?;
    let group = l.next()?.to_string();
    let preset = l.next()?.to_string();
    let locked = l.next()? == "1";
    Some((id, Shown { group, preset, locked }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcements_round_trip() {
        let s = Shown { group: "Witchcraft".into(), preset: "fiShbRaiN - witchcraft".into(), locked: true };
        assert_eq!(decode(encode(7, &s).as_bytes()), Some((7, s)));
        assert_eq!(decode(b"FXM1...."), None);
    }
}

/// Where the other visual lives on this machine, and the follow setting (projectM's follow.txt).
pub fn projectm_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    return Some(std::path::Path::new(&std::env::var_os("LOCALAPPDATA")?).join("Programs").join("ART projectM"));
    #[cfg(target_os = "macos")]
    return Some(std::path::Path::new(&std::env::var_os("HOME")?).join("Applications/projectM.app/Contents/MacOS"));
    #[cfg(all(unix, not(target_os = "macos")))]
    return Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".local/opt/projectm"));
}

/// The follow setting's file: next to projectM, except on the Mac (not inside the signed .app):
/// ~/Library/Application Support/projectM/follow.txt.
pub fn follow_file() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    return Some(std::path::Path::new(&std::env::var_os("HOME")?).join("Library/Application Support/projectM/follow.txt"));
    #[cfg(not(target_os = "macos"))]
    return projectm_dir().map(|d| d.join("follow.txt"));
}

pub fn follow_setting() -> bool {
    follow_file().and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|t| t.trim() == "1")
}

pub fn save_follow(on: bool) {
    if let Some(f) = follow_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
}

/// Starts the other visual ("projectm" / "flux_music") on its own; false if it isn't installed here.
pub fn launch(app: &str) -> bool {
    let exe = match app {
        "projectm" => projectm_dir().map(|d| d.join(if cfg!(windows) { "projectm-music.exe" } else if cfg!(target_os = "macos") { "projectm-music" } else { "projectm" })),
        #[cfg(windows)]
        "flux_music" => std::env::var_os("LOCALAPPDATA").map(|l| std::path::Path::new(&l).join("Programs").join("ART Flux Music").join("flux-music.exe")),
        #[cfg(all(unix, not(target_os = "macos")))]
        "flux_music" => std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/bin/flux-music")),
        _ => None, // the Mac's Flux Music is a screensaver
    };
    let Some(exe) = exe.filter(|e| e.exists()) else { return false };
    let mut c = std::process::Command::new(&exe);
    if let Some(d) = exe.parent() {
        c.current_dir(d);
    }
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c.spawn().is_ok()
}
