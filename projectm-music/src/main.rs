// projectM: MilkDrop presets moving to what this PC plays (its sound card), or when it is quiet to the music any
// Flux Music sender on the LAN plays (the wave packets, FXW1).
//   projectm-music                  fullscreen (a window after Esc): a new preset every 30 s. Keys, as in Winamp's MilkDrop:
//       F / double-click / Alt+Enter fullscreen, Esc leaves it   Space / → / N next (blend)   H next (hard cut)
//       Backspace / ← previous   L / Scroll Lock lock the preset   R random or in order   G next group
//       Z X C V B: the player's previous / play / pause / stop / next (media keys)   ↑ ↓ volume
//   projectm-music /s               the screensaver (projectM.scr): every monitor, closes on any input
//   S (window)                      follow on / off: show what the projectM that changed last shows (sync.rs)
//   G (window)                      the next group: All presets, then each folder in groups\ (your picks)
//   --group NAME                    start in that group (window and screensaver)
//   --record DIR --preset NAME --size WxH --seconds S   frames of one preset for GIFs and watches: a calm sound,
//       10 s to settle, then S seconds at 15 fps as DIR\0001.png ... (the watch / ESP32 versions)
//   Remote: UDP 127.0.0.1:47778 "next" / "prev" / "lock" / "lock on" / "lock off" / "group" / "status" (control.rs)
//   projectm-music --carousel WORD  only the presets whose name has every WORD (a+b), in order, 10 s each; Space / → next,
//                                   ← previous; the window title shows the preset's name
//   ... --carousel WORD --snapshots DIR   a small window photographs each of those presets after 10 s of a test beat
//                                   (DIR\001.jpg ...) and closes: to pick one by eye
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod control;
mod sync;
mod ffi;
mod media;
#[cfg(windows)]
mod local;
mod wave;

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glutin::config::ConfigTemplateBuilder;
#[allow(unused_imports)] // GlProfile: desktop OpenGL only
use glutin::context::{ContextAttributesBuilder, GlProfile, NotCurrentGlContext, Version};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::prelude::*;
use glutin::surface::{SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use glutin_winit::DisplayBuilder;
use raw_window_handle::HasWindowHandle;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

struct Gl {
    surface: glutin::surface::Surface<WindowSurface>,
    context: glutin::context::PossiblyCurrentContext,
}

enum Mode {
    Window,
    Saver,
    Carousel,
}

struct App {
    mode: Mode,
    presets: Vec<PathBuf>,
    root: PathBuf,
    /// "All" (presets\) and then each folder in groups\; `group` is the one playing.
    groups: Vec<(String, PathBuf)>,
    group: usize,
    index: usize,
    shown_at: Instant,
    window: Option<Window>,
    gl: Option<Gl>,
    pm: Option<ffi::ProjectM>,
    wave: wave::Wave,
    #[cfg(windows)]
    local: local::Local,
    start: Instant,
    first_cursor: Option<PhysicalPosition<f64>>,
    last_click: Option<Instant>,
    music_on: bool,
    seed: u32,
    last_saved: u32,
    /// L / Scroll Lock: the preset stays. R: in order instead of random. Presets seen, for Backspace.
    locked: bool,
    in_order: bool,
    history: Vec<usize>,
    alt: bool,
    /// Fullscreen over every monitor (F / double-click / Alt+Enter toggle, Esc leaves).
    full: bool,
    /// The default preset (default.txt), shown first.
    start_at: Option<usize>,
    control: control::Control,
    /// Follow mode, and the announcements (sync.rs).
    follow: bool,
    sync: sync::Sync,
    followed_once: bool,
    last_ask: Option<Instant>,
    /// Snapshot run: where the photos go, frames drawn of the current preset, and glReadPixels.
    snap_dir: Option<PathBuf>,
    /// Record run: (size, frames to keep); frames go to snap_dir as 0001.png ...
    record: Option<((u32, u32), u32)>,
    kept: u32,
    frames: u32,
    read_pixels: Option<ReadPixels>,
}

type ReadPixels = unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut std::ffi::c_void);
const SNAP_FRAMES: u32 = 600; // 10 s at 60 fps: many presets stay dark for their first seconds

/// Next to the exe: presets\ (MilkDrop .milk files, any depth) and textures\.
fn data_dir(name: &str) -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(name))).unwrap_or_else(|| name.into())
}

fn milk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            milk_files(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("milk")) {
            out.push(p);
        }
    }
}

/// The presets for this run: every one, or (carousel) the ones whose name contains `word`, sorted by name.
fn pick_presets(root: &Path, word: Option<&str>) -> Vec<PathBuf> {
    let mut all = Vec::new();
    milk_files(root, &mut all);
    if let Some(w) = word {
        // Every word must be in the name ("witchcraft flexi" or "witchcraft+flexi").
        let words: Vec<String> = w.to_lowercase().split(|c: char| c == '+' || c.is_whitespace()).filter(|x| !x.is_empty()).map(String::from).collect();
        all.retain(|p| p.file_stem().is_some_and(|s| { let s = s.to_string_lossy().to_lowercase(); words.iter().all(|w| s.contains(w.as_str())) }));
        all.sort_by_key(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()));
    }
    all
}

/// default.txt: "group=NAME" and "preset=NAME" (no .milk), both lowercase-compared; missing = All, random.
fn default_start() -> (Option<String>, Option<String>) {
    let text = std::fs::read_to_string(data_dir("default.txt")).unwrap_or_default();
    let get = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(k)).map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty());
    (get("group="), get("preset="))
}

/// "All" first, then the folders in groups\ by name.
fn list_groups() -> Vec<(String, PathBuf)> {
    let mut g: Vec<(String, PathBuf)> = std::fs::read_dir(data_dir("groups"))
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), p))
        .collect();
    g.sort();
    // "All" only where the full pack is installed (smaller devices may get only some groups)
    let mut all = Vec::new();
    milk_files(&data_dir("presets"), &mut all);
    if !all.is_empty() || g.is_empty() {
        g.insert(0, ("All".into(), data_dir("presets")));
    }
    g
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = args.get(1).cloned().unwrap_or_default().to_lowercase();
    if ["/c", "-c", "/p", "-p"].iter().any(|a| arg.starts_with(a)) {
        return; // Windows screensaver settings and preview: nothing to show
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let carousel = args.windows(2).find(|w| w[0] == "--carousel").map(|w| w[1].clone());
    let arg_of = |k: &str| args.windows(2).find(|w| w[0] == k).map(|w| w[1].clone());
    let record_dir = arg_of("--record").map(PathBuf::from);
    let record = record_dir.as_ref().map(|_| {
        let (w, h) = arg_of("--size").and_then(|s| s.split_once('x').map(|(a, b)| (a.parse().unwrap_or(320), b.parse().unwrap_or(240)))).unwrap_or((320, 240));
        let secs: u32 = arg_of("--seconds").and_then(|s| s.parse().ok()).unwrap_or(8);
        ((w, h), secs * 15)
    });
    let snap_dir = arg_of("--snapshots").map(PathBuf::from).or(record_dir);
    if let Some(d) = &snap_dir {
        std::fs::create_dir_all(d).expect("snapshot folder");
    }
    let mode = match (&carousel, arg.starts_with("/s") || arg.starts_with("-s")) {
        (Some(_), _) => Mode::Carousel,
        (None, true) => Mode::Saver,
        _ => Mode::Window,
    };
    let control = control::Control::new();
    // One projectM window at a time (Joint Remote's launch button may be pressed while it runs): a second window exits.
    if matches!(mode, Mode::Window) && !control.listening() && !args.iter().any(|a| a == "--record" || a == "--snapshots") {
        log::info!("projectM is already open");
        return;
    }
    let groups = list_groups();
    // default.txt next to the exe: the group and preset it starts with.
    let (def_group, def_preset) = default_start();
    let wanted = args.windows(2).find(|w| w[0] == "--group").map(|w| w[1].to_lowercase()).or(def_group);
    let group = wanted.and_then(|w| groups.iter().position(|(n, _)| n.to_lowercase() == w)).unwrap_or(0);
    let root = groups[group].1.clone();
    let presets = pick_presets(&root, carousel.as_deref());
    log::info!("{} presets", presets.len());
    let wanted_preset = arg_of("--preset").map(|p| p.to_lowercase());
    let start_at = if let Some(w) = &wanted_preset {
        presets.iter().position(|p| p.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == *w))
    } else if carousel.is_none() {
        def_preset.and_then(|d| presets.iter().position(|p| p.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == d)))
    } else {
        None
    };
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() | 1);
    let mut app = App {
        mode,
        presets,
        root,
        groups,
        group,
        index: 0,
        shown_at: Instant::now(),
        window: None,
        gl: None,
        pm: None,
        wave: wave::Wave::new(),
        #[cfg(windows)]
        local: local::Local::start(),
        start: Instant::now(),
        first_cursor: None,
        last_click: None,
        music_on: false,
        seed,
        last_saved: 0,
        locked: false,
        in_order: false,
        history: Vec::new(),
        alt: false,
        full: false,
        start_at,
        control,
        // Remembered in follow.txt next to the exe ("1" = follow), so it holds across restarts and can be set while
        // projectM is closed (the desktop apps write it for Joint Remote's Seguir button).
        follow: args.iter().any(|a| a == "--follow") || sync::follow_setting(),
        sync: sync::Sync::new(seed),
        followed_once: false,
        last_ask: None,
        snap_dir,
        record,
        kept: 0,
        frames: 0,
        read_pixels: None,
    };
    EventLoop::new().unwrap().run_app(&mut app).unwrap();
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = if let Mode::Saver = self.mode {
            // One borderless window over every monitor, like FluxMusic.scr.
            let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for m in el.available_monitors() {
                let (p, s) = (m.position(), m.size());
                (x0, y0) = (x0.min(p.x), y0.min(p.y));
                (x1, y1) = (x1.max(p.x + s.width as i32), y1.max(p.y + s.height as i32));
            }
            Window::default_attributes()
                .with_title("projectM")
                .with_decorations(false)
                .with_window_level(winit::window::WindowLevel::AlwaysOnTop)
                .with_position(PhysicalPosition::new(x0, y0))
                .with_inner_size(PhysicalSize::new((x1 - x0) as u32, (y1 - y0) as u32))
        } else if let Some(((w, h), _)) = self.record {
            Window::default_attributes().with_title("projectM").with_resizable(false).with_inner_size(PhysicalSize::new(w, h))
        } else if self.snap_dir.is_some() {
            Window::default_attributes().with_title("projectM").with_resizable(false).with_inner_size(PhysicalSize::new(480, 270))
        } else {
            Window::default_attributes().with_title("projectM").with_inner_size(winit::dpi::LogicalSize::new(1280, 720))
        };
        let (window, config) = DisplayBuilder::new()
            .with_window_attributes(Some(attrs))
            .build(el, ConfigTemplateBuilder::new(), |c| c.max_by_key(|c| c.num_samples()).unwrap())
            .unwrap();
        let window = window.unwrap();
        log::debug!("window ok");
        if let Mode::Saver = self.mode {
            window.set_cursor_visible(false);
        }
        // It starts fullscreen, like a screensaver. Esc / F / double-click leave it.
        let raw = window.window_handle().unwrap().as_raw();
        let display = config.display();
        // projectM 4 draws with OpenGL 3.3 core.
        #[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
        let ctx_attrs = ContextAttributesBuilder::new()
            .with_profile(GlProfile::Core)
            .with_context_api(glutin::context::ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw));
        // Raspberry Pi: libprojectM built for OpenGL ES 3 (the Pi 4 has GL 3.1 only).
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        let ctx_attrs = ContextAttributesBuilder::new()
            .with_context_api(glutin::context::ContextApi::Gles(Some(Version::new(3, 0))))
            .build(Some(raw));
        let size = window.inner_size();
        let (w, h) = (NonZeroU32::new(size.width.max(1)).unwrap(), NonZeroU32::new(size.height.max(1)).unwrap());
        let surface = unsafe {
            display
                .create_window_surface(&config, &SurfaceAttributesBuilder::<WindowSurface>::new().build(raw, w, h))
                .unwrap()
        };
        let context = unsafe { display.create_context(&config, &ctx_attrs).unwrap() }.make_current(&surface).unwrap();
        log::debug!("gl context ok");
        let rp = display.get_proc_address(&std::ffi::CString::new("glReadPixels").unwrap());
        self.read_pixels = (!rp.is_null()).then(|| unsafe { std::mem::transmute::<*const std::ffi::c_void, ReadPixels>(rp) });
        let _ = surface.set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::new(1).unwrap()));

        if !ffi::init_gl() {
            el.exit();
            return;
        }
        log::debug!("creating projectM");
        let pm = ffi::ProjectM::new(&data_dir("textures").to_string_lossy()).expect("projectM");
        log::debug!("projectM ok");
        pm.resize(size.width, size.height);
        self.pm = Some(pm);
        self.gl = Some(Gl { surface, context });
        self.window = Some(window);
        self.start = Instant::now();
        // Fullscreen like a screensaver, over every screen as one.
        if matches!(self.mode, Mode::Window) && self.record.is_none() {
            self.set_fullscreen(true);
            if !self.follow {
                self.sync.announce_app("projectm"); // devices that follow this one switch to projectM
            }
        }
        if !matches!(self.mode, Mode::Carousel) {
            self.index = self.start_at.take().unwrap_or_else(|| self.random());
        }
        self.show(false);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let ready = matches!(self.mode, Mode::Saver) && self.start.elapsed() > Duration::from_secs(1);
        match event {
            WindowEvent::CloseRequested => el.exit(),
            // Screensaver: any input after the first second closes it.
            WindowEvent::KeyboardInput { is_synthetic: false, .. } | WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. }
                if ready =>
            {
                el.exit()
            }
            WindowEvent::CursorMoved { position, .. } if ready => match self.first_cursor {
                None => self.first_cursor = Some(position),
                Some(p) if (position.x - p.x).abs() > 10.0 || (position.y - p.y).abs() > 10.0 => el.exit(),
                _ => (),
            },
            WindowEvent::ModifiersChanged(m) => self.alt = m.state().alt_key(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => match event.logical_key {
                Key::Named(NamedKey::Enter) if self.alt => self.toggle_fullscreen(),
                Key::Named(NamedKey::Space | NamedKey::ArrowRight) => self.next(true),
                Key::Named(NamedKey::ArrowLeft | NamedKey::Backspace) => self.prev(),
                Key::Named(NamedKey::Escape) => self.set_fullscreen(false),
                Key::Named(NamedKey::ScrollLock) => self.toggle_lock(),
                Key::Named(NamedKey::ArrowUp) => media::key(media::VOLUME_UP),
                Key::Named(NamedKey::ArrowDown) => media::key(media::VOLUME_DOWN),
                Key::Character(c) => match c.to_lowercase().as_str() {
                    "n" => self.next(true),
                    "h" => self.next(false),
                    "f" => self.toggle_fullscreen(),
                    "l" => self.toggle_lock(),
                    "s" if !matches!(self.mode, Mode::Saver) => self.set_follow(!self.follow),
                    "r" => {
                        self.in_order = !self.in_order;
                        self.update_title();
                    }
                    "g" if !matches!(self.mode, Mode::Saver) => self.next_group(),
                    "z" => media::key(media::PREV_TRACK),
                    "x" | "c" => media::key(media::PLAY_PAUSE), // media keys have one play/pause key
                    "v" => media::key(media::STOP),
                    "b" => media::key(media::NEXT_TRACK),
                    _ => (),
                },
                _ => (),
            },
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                if self.last_click.is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
                    self.toggle_fullscreen();
                    self.last_click = None;
                } else {
                    self.last_click = Some(Instant::now());
                }
            }
            WindowEvent::Resized(s) => {
                if let (Some(gl), Some(pm)) = (&self.gl, &self.pm) {
                    if let (Some(w), Some(h)) = (NonZeroU32::new(s.width), NonZeroU32::new(s.height)) {
                        gl.surface.resize(&gl.context, w, h);
                        pm.resize(s.width, s.height);
                    }
                }
            }
            WindowEvent::RedrawRequested => self.draw(),
            _ => (),
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        for c in self.control.poll() {
            match c {
                control::Cmd::Next => self.next(true),
                control::Cmd::Prev => self.prev(),
                control::Cmd::Lock(None) => self.toggle_lock(),
                control::Cmd::Lock(Some(on)) => {
                    self.locked = on;
                    self.update_title();
                    self.announce();
                }
                control::Cmd::Group => self.next_group(),
                control::Cmd::Follow(on) => self.set_follow(on.unwrap_or(!self.follow)),
                control::Cmd::Status(to) => {
                    let preset = self.presets.get(self.index).and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    self.control.reply(to, self.locked, self.follow, &self.groups[self.group].0, &preset);
                }
            }
        }
        if let Some(other) = self.sync.poll() {
            if self.follow {
                self.follow_to(&other);
                self.followed_once = true;
            }
        }
        if std::mem::take(&mut self.sync.asked) {
            self.announce(); // every open projectM answers
            if !self.follow {
                self.sync.announce_app("projectm");
            }
        }
        // Follow covers the visual too: the leader opened Flux Music, so this one opens it and closes.
        if let Some(app) = self.sync.app.take() {
            if self.follow && app == "flux_music" && matches!(self.mode, Mode::Window) && sync::launch("flux_music") {
                el.exit();
                return;
            }
        }
        // Following but nothing heard yet (just opened): ask what the others show, every 2 s until someone answers.
        if self.follow && !self.followed_once && self.last_ask.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.last_ask = Some(Instant::now());
            self.sync.ask();
        }
        let every = if let Mode::Carousel = self.mode { 10 } else { 30 };
        if let Some((_, keep)) = self.record {
            // 10 s to settle, then every 4th frame (15 fps)
            if self.frames > SNAP_FRAMES && self.frames % 4 == 0 && self.last_saved != self.frames {
                self.last_saved = self.frames;
                self.kept += 1;
                self.snapshot();
                if self.kept >= keep {
                    el.exit();
                    return;
                }
            }
        } else if self.snap_dir.is_some() {
            if self.frames >= SNAP_FRAMES {
                self.snapshot();
                if self.index + 1 >= self.presets.len() {
                    el.exit();
                    return;
                }
                self.step(1);
            }
        } else if !self.locked && !self.follow && self.shown_at.elapsed() > Duration::from_secs(every) {
            self.next(true);
        }
        if let Some(w) = &self.window {
            w.request_redraw(); // vsync paces it
        }
        el.set_control_flow(ControlFlow::Poll);
    }
}

impl App {
    fn random(&mut self) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as usize % self.presets.len().max(1)
    }

    fn next_group(&mut self) {
        self.group = (self.group + 1) % self.groups.len();
        self.root = self.groups[self.group].1.clone();
        self.presets = pick_presets(&self.root, None);
        log::info!("group {}: {} presets", self.groups[self.group].0, self.presets.len());
        if let Mode::Carousel = self.mode {
            self.mode = Mode::Window; // a group plays all of its presets
        }
        self.history.clear();
        self.index = self.random();
        self.show(true);
    }

    /// Space / N / H and the timer: the next one in order (carousel, R) or a random one.
    fn next(&mut self, smooth: bool) {
        if self.presets.is_empty() {
            return;
        }
        self.history.push(self.index);
        if self.history.len() > 200 {
            self.history.remove(0);
        }
        if matches!(self.mode, Mode::Carousel) || self.in_order {
            self.index = (self.index + 1) % self.presets.len();
        } else {
            self.index = self.random();
        }
        self.show(smooth && !matches!(self.mode, Mode::Carousel));
    }

    fn prev(&mut self) {
        match self.history.pop() {
            Some(i) if i < self.presets.len() => {
                self.index = i;
                self.show(!matches!(self.mode, Mode::Carousel));
            }
            _ => self.step(-1),
        }
    }

    fn toggle_lock(&mut self) {
        self.locked = !self.locked;
        self.update_title();
        self.announce();
    }

    fn step(&mut self, by: isize) {
        let n = self.presets.len() as isize;
        if n == 0 {
            return;
        }
        self.index = (self.index as isize + by).rem_euclid(n) as usize;
        // The carousel cuts straight to the next one, so each preset is seen on its own.
        self.show(!matches!(self.mode, Mode::Carousel));
    }

    fn show(&mut self, smooth: bool) {
        self.shown_at = Instant::now();
        self.frames = 0;
        let (Some(pm), Some(p)) = (&self.pm, self.presets.get(self.index)) else { return };
        pm.load(&p.to_string_lossy(), smooth);
        self.update_title();
        self.announce();
    }

    fn shown(&self) -> sync::Shown {
        let preset = self.presets.get(self.index).and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        sync::Shown { group: self.groups[self.group].0.clone(), preset, locked: self.locked }
    }

    /// Every open projectM announces what it shows, follower or not (with Follow on everywhere, opening projectM must
    /// pick up what another device shows). No echo loop: a follower already showing that preset doesn't change or announce.
    fn announce(&self) {
        if self.record.is_none() && self.snap_dir.is_none() {
            self.sync.announce(&self.shown());
        }
    }

    fn set_follow(&mut self, on: bool) {
        self.follow = on;
        self.followed_once = false; // switching follow on: ask for what the others show now
        sync::save_follow(on);
        self.update_title();
        if !on {
            self.announce();
        }
    }

    /// Shows the same preset (and lock) as another projectM, from whichever of this one's groups has it.
    fn follow_to(&mut self, other: &sync::Shown) {
        self.locked = other.locked;
        let want = other.preset.to_lowercase();
        let stem = |p: &PathBuf| p.file_stem().map(|s| s.to_string_lossy().to_lowercase());
        if self.presets.get(self.index).and_then(stem).as_deref() == Some(want.as_str()) {
            self.update_title();
            return;
        }
        let mut order: Vec<usize> = (0..self.groups.len()).collect();
        if let Some(g) = self.groups.iter().position(|(n, _)| n.eq_ignore_ascii_case(&other.group)) {
            order.retain(|&x| x != g);
            order.insert(0, g);
        }
        for g in order {
            let list = pick_presets(&self.groups[g].1, None);
            if let Some(i) = list.iter().position(|p| stem(p).as_deref() == Some(want.as_str())) {
                (self.group, self.root, self.presets, self.index) = (g, self.groups[g].1.clone(), list, i);
                self.show(true);
                return;
            }
        }
        log::info!("follow: {} isn't here", other.preset);
    }

    /// Group, preset, and the Locked / In order state (no text is drawn over the visuals).
    fn update_title(&self) {
        let Some(p) = self.presets.get(self.index) else { return };
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let folder = p.parent().and_then(|d| d.strip_prefix(&self.root).ok()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let mut title = match self.mode {
            Mode::Carousel => format!("{}/{}  {name}  ({folder})", self.index + 1, self.presets.len()),
            _ if self.groups[self.group].0 != "All" => format!("projectM  ·  {}  ·  {name}", self.groups[self.group].0),
            _ => format!("projectM  {name}"),
        };
        if self.follow {
            title.push_str(if lang_es() { "  ·  🔗 Siguiendo" } else { "  ·  🔗 Following" });
        }
        if self.locked {
            title.push_str(if lang_es() { "  ·  🔒 Bloqueado" } else { "  ·  🔒 Locked" });
        }
        if self.in_order && !matches!(self.mode, Mode::Carousel) {
            title.push_str(if lang_es() { "  ·  En orden" } else { "  ·  In order" });
        }
        log::info!("{title}");
        if let Some(w) = &self.window {
            w.set_title(&title);
        }
    }

    /// Saves what the window shows as DIR\NNN.jpg (NNN = the preset's number in the carousel).
    fn snapshot(&self) {
        let (Some(dir), Some(rp), Some(w)) = (&self.snap_dir, self.read_pixels, &self.window) else {
            log::error!("snapshot {}: nothing to read", self.index + 1);
            return;
        };
        log::info!("snapshot {}", self.index + 1);
        let s = w.inner_size();
        let mut px = vec![0u8; (s.width * s.height * 4) as usize]; // RGBA: rows stay 4-byte aligned at any width
        unsafe { rp(0, 0, s.width as i32, s.height as i32, 0x1908 /* GL_RGBA */, 0x1401 /* GL_UNSIGNED_BYTE */, px.as_mut_ptr().cast()) };
        let Some(img) = image::RgbaImage::from_raw(s.width, s.height, px).map(|i| image::DynamicImage::ImageRgba8(i).to_rgb8()) else {
            log::error!("snapshot {}: window is {}x{}", self.index + 1, s.width, s.height);
            return;
        };
        let img = image::imageops::flip_vertical(&img); // OpenGL rows start at the bottom
        let path = if self.record.is_some() { dir.join(format!("{:04}.png", self.kept)) } else { dir.join(format!("{:03}.jpg", self.index + 1)) };
        if let Err(e) = img.save(&path) {
            log::error!("{}: {e}", path.display());
        }
    }

    fn toggle_fullscreen(&mut self) {
        self.set_fullscreen(!self.full);
    }

    /// Fullscreen = one borderless window over every monitor (like the screensaver); off = a normal 1280x720 window.
    fn set_fullscreen(&mut self, on: bool) {
        self.full = on;
        let Some(w) = &self.window else { return };
        let monitors: Vec<_> = w.available_monitors().collect();
        w.set_cursor_visible(!on);
        if !on {
            w.set_fullscreen(None);
            w.set_decorations(true);
            let _ = w.request_inner_size(winit::dpi::LogicalSize::new(1280, 720));
            if let Some(m) = w.primary_monitor().or_else(|| monitors.first().cloned()) {
                w.set_outer_position(PhysicalPosition::new(m.position().x + 100, m.position().y + 100));
            }
            return;
        }
        if monitors.len() < 2 {
            w.set_fullscreen(Some(Fullscreen::Borderless(None)));
            return;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for m in &monitors {
            let (p, s) = (m.position(), m.size());
            (x0, y0) = (x0.min(p.x), y0.min(p.y));
            (x1, y1) = (x1.max(p.x + s.width as i32), y1.max(p.y + s.height as i32));
        }
        w.set_fullscreen(None);
        w.set_decorations(false);
        w.set_outer_position(PhysicalPosition::new(x0, y0));
        let _ = w.request_inner_size(PhysicalSize::new((x1 - x0) as u32, (y1 - y0) as u32));
    }

    fn draw(&mut self) {
        let (Some(gl), Some(pm)) = (&self.gl, &self.pm) else { return };
        // The PC's own sound first; when it is quiet, the newest device playing on the network.
        let net = self.wave.poll(); // drained every frame either way, so it never lags
        #[cfg(windows)]
        let own = self.local.take();
        #[cfg(not(windows))]
        let own: Option<Vec<f32>> = None;
        let samples = if self.record.is_some() {
            calm_sound(self.frames)
        } else if self.snap_dir.is_some() {
            test_beat(self.frames)
        } else {
            own.unwrap_or(net)
        };
        if samples.is_empty() == self.music_on {
            self.music_on = !samples.is_empty();
            log::info!("music {}", if self.music_on { "on" } else { "off" });
        }
        // No music anywhere: a soft calm sound keeps the preset drawing (some presets fade to black in silence).
        let samples = if samples.is_empty() && self.record.is_none() && self.snap_dir.is_none() {
            calm_sound(self.frames).into_iter().map(|v| v * 0.5).collect()
        } else {
            samples
        };
        self.frames += 1;
        pm.add_mono(&samples);
        pm.render();
        let _ = gl.surface.swap_buffers(&gl.context);
    }
}

/// One frame (1/60 s at 44.1 kHz) of a test beat for snapshots: a kick twice a second, a hum and some hiss.
fn test_beat(frame: u32) -> Vec<f32> {
    let n = (wave::OUT_RATE / 60.0) as usize;
    (0..n)
        .map(|i| {
            let t = (frame as f32 * n as f32 + i as f32) / wave::OUT_RATE;
            let since_kick = t % 0.5;
            let kick = (std::f32::consts::TAU * 55.0 * since_kick).sin() * (-since_kick * 12.0).exp();
            let hum = 0.3 * (std::f32::consts::TAU * 440.0 * t).sin() * (std::f32::consts::TAU * 0.5 * t).sin();
            let hiss = 0.1 * ((i as f32 * 12.9898 + frame as f32 * 78.233).sin() * 43758.547).fract();
            0.8 * kick + hum + hiss
        })
        .collect()
}

/// Spanish when Windows' display language is Spanish (Automatic); PROJECTM_LANG=en / es overrides it.
fn lang_es() -> bool {
    if let Ok(l) = std::env::var("PROJECTM_LANG") {
        return l.to_lowercase().starts_with("es");
    }
    media::ui_lang_is_spanish()
}

/// One frame of a calm sound for recordings (calm only): a soft chord that swells slowly, no beats.
fn calm_sound(frame: u32) -> Vec<f32> {
    let n = (wave::OUT_RATE / 60.0) as usize;
    (0..n)
        .map(|i| {
            let t = (frame as f32 * n as f32 + i as f32) / wave::OUT_RATE;
            let swell = 0.5 + 0.5 * (std::f32::consts::TAU * 0.125 * t).sin();
            let tone = |hz: f32| (std::f32::consts::TAU * hz * t).sin();
            0.25 * swell * (tone(110.0) + 0.6 * tone(220.0) + 0.3 * tone(330.0))
        })
        .collect()
}
