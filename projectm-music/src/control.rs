//! Remote control from this device only (UDP 127.0.0.1:47778, one word per packet): "next", "prev", "lock"
//! (toggle), "lock on", "lock off", "group", "follow" / "follow on" / "follow off", and "status", answered to the sender with one JSON line:
//! {"projectm":true,"locked":false,"group":"All","preset":"..."}. On every device the app Joint Remote already pairs with (Joint Remote on
//! Android, the A.R.T. desktop app on PCs and Macs) relays its signed requests here; the LAN can't reach it directly.

use std::net::UdpSocket;

pub const PORT: u16 = 47778;

#[derive(Debug, PartialEq)]
pub enum Cmd {
    Next,
    Prev,
    Lock(Option<bool>),
    Group,
    /// Follow mode: on, off, or toggle.
    Follow(Option<bool>),
    /// Answer to this address with the state.
    Status(std::net::SocketAddr),
}

pub fn parse(p: &[u8], from: std::net::SocketAddr) -> Option<Cmd> {
    match std::str::from_utf8(p).ok()?.trim().to_lowercase().as_str() {
        "next" => Some(Cmd::Next),
        "prev" | "previous" => Some(Cmd::Prev),
        "lock" => Some(Cmd::Lock(None)),
        "lock on" => Some(Cmd::Lock(Some(true))),
        "lock off" | "unlock" => Some(Cmd::Lock(Some(false))),
        "group" => Some(Cmd::Group),
        "follow" => Some(Cmd::Follow(None)),
        "follow on" => Some(Cmd::Follow(Some(true))),
        "follow off" | "unfollow" => Some(Cmd::Follow(Some(false))),
        "status" | "ping" => Some(Cmd::Status(from)),
        _ => None,
    }
}

pub struct Control(Option<UdpSocket>);

impl Control {
    pub fn reply(&self, to: std::net::SocketAddr, locked: bool, follow: bool, group: &str, preset: &str) {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let msg = format!(r#"{{"projectm":true,"locked":{locked},"follow":{follow},"group":"{}","preset":"{}"}}"#, esc(group), esc(preset));
        if let Some(s) = &self.0 {
            let _ = s.send_to(msg.as_bytes(), to);
        }
    }

    pub fn new() -> Self {
        let s = UdpSocket::bind(("127.0.0.1", PORT)).and_then(|s| s.set_nonblocking(true).map(|_| s));
        if let Err(e) = &s {
            log::warn!("control: cannot listen on 127.0.0.1:{PORT}: {e}"); // a second projectM: the first one gets the commands
        }
        Control(s.ok())
    }

    pub fn listening(&self) -> bool {
        self.0.is_some()
    }

    pub fn poll(&self) -> Vec<Cmd> {
        let mut buf = [0u8; 64];
        let mut out = Vec::new();
        while let Some(Ok((n, from))) = self.0.as_ref().map(|s| s.recv_from(&mut buf)) {
            out.extend(parse(&buf[..n], from));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let a: std::net::SocketAddr = "127.0.0.1:5000".parse().unwrap();
        assert_eq!(parse(b"next\n", a), Some(Cmd::Next));
        assert_eq!(parse(b"Prev", a), Some(Cmd::Prev));
        assert_eq!(parse(b"lock", a), Some(Cmd::Lock(None)));
        assert_eq!(parse(b"lock off", a), Some(Cmd::Lock(Some(false))));
        assert_eq!(parse(b"status", a), Some(Cmd::Status(a)));
        assert_eq!(parse(b"rm -rf", a), None);
    }
}
