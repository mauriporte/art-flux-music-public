//! Windows-only bits: a window that never takes focus, global hotkeys, the right-click menu, saved preferences.

use crate::prefs::{Lang, Prefs};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_MENU},
    UI::WindowsAndMessaging::*,
};

/// Never activates: clicks and toggles leave the game on the other monitor focused (and fullscreen).
/// winit rewrites the extended style on every flag change, so this runs again after each one.
pub fn no_activate(hwnd: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = ex | (WS_EX_NOACTIVATE | WS_EX_APPWINDOW) as isize;
        if want != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
        }
    }
}

pub fn show_no_activate(hwnd: HWND) {
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
}

/// The game keeps the CPU when both want it.
pub fn lower_priority() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS};
    unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };
}

/// True when another Flux Music window holds the named mutex (kept for the process's lifetime).
pub fn already_running() -> bool {
    use windows_sys::Win32::{Foundation::{GetLastError, ERROR_ALREADY_EXISTS}, System::Threading::CreateMutexW};
    let name: Vec<u16> = r"Local\ART.FluxMusic.Window".encode_utf16().chain(Some(0)).collect();
    unsafe { !CreateMutexW(std::ptr::null(), 0, name.as_ptr()).is_null() && GetLastError() == ERROR_ALREADY_EXISTS }
}

pub fn system_is_spanish() -> bool {
    unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == 0x0a }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    OnTop,
    Borderless,
    LowPower,
    Lang(Lang),
    Close,
}

/// Ctrl+Alt+T / B / L, read globally so they work while the game has focus. Fires once per press.
pub struct Hotkeys {
    down: [bool; 3],
}

impl Hotkeys {
    pub fn new() -> Self {
        Hotkeys { down: [false; 3] }
    }

    pub fn poll(&mut self) -> Option<Cmd> {
        let pressed = |vk: i32| unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 };
        let chord = pressed(VK_CONTROL as i32) && pressed(VK_MENU as i32);
        let mut fired = None;
        for (i, (key, cmd)) in [(b'T', Cmd::OnTop), (b'B', Cmd::Borderless), (b'L', Cmd::LowPower)].into_iter().enumerate() {
            let now = chord && pressed(key as i32);
            if now && !self.down[i] {
                fired = Some(cmd);
            }
            self.down[i] = now;
        }
        fired
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The on-screen button: a right-click menu at the cursor. Returns the picked command.
pub fn menu(hwnd: HWND, p: &Prefs) -> Option<Cmd> {
    let es = p.spanish();
    let t = |en: &'static str, sp: &'static str| if es { sp } else { en };
    let cmds = [
        Cmd::OnTop,
        Cmd::Borderless,
        Cmd::LowPower,
        Cmd::Lang(Lang::Auto),
        Cmd::Lang(Lang::En),
        Cmd::Lang(Lang::Es),
        Cmd::Close,
    ];
    unsafe {
        let m = CreatePopupMenu();
        let langs = CreatePopupMenu();
        let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        let add = |menu, flags, id: usize, text: &str| AppendMenuW(menu, MF_STRING | flags, id + 1, wide(text).as_ptr());
        add(m, check(p.on_top), 0, t("Always on top\tCtrl+Alt+T", "Siempre visible\tCtrl+Alt+T"));
        add(m, check(p.borderless), 1, t("Borderless\tCtrl+Alt+B", "Sin bordes\tCtrl+Alt+B"));
        add(m, check(p.low_power), 2, t("Low power (30 fps)\tCtrl+Alt+L", "Bajo consumo (30 fps)\tCtrl+Alt+L"));
        add(langs, check(p.lang == Lang::Auto), 3, t("Automatic", "Automático"));
        add(langs, check(p.lang == Lang::En), 4, "English");
        add(langs, check(p.lang == Lang::Es), 5, "Español");
        AppendMenuW(m, MF_POPUP, langs as usize, wide(t("Language", "Idioma")).as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        add(m, 0, 6, t("Close", "Cerrar"));
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // No SetForegroundWindow first: that would pull the game out of fullscreen. Esc or a pick closes the menu.
        let id = TrackPopupMenuEx(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, pt.x, pt.y, hwnd, std::ptr::null());
        DestroyMenu(m); // also destroys the submenu
        (id > 0).then(|| cmds[id as usize - 1])
    }
}
