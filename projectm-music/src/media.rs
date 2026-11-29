//! The player keys: Windows media keys, so they drive whatever player is running (Spotify, a browser...).

pub const NEXT_TRACK: u16 = 0xB0;
pub const PREV_TRACK: u16 = 0xB1;
pub const STOP: u16 = 0xB2;
pub const PLAY_PAUSE: u16 = 0xB3;
pub const VOLUME_DOWN: u16 = 0xAE;
pub const VOLUME_UP: u16 = 0xAF;

#[cfg(windows)]
pub fn key(vk: u16) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    let input = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    let both = [input(KEYEVENTF_EXTENDEDKEY), input(KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP)];
    unsafe { SendInput(2, both.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
}

#[cfg(not(windows))]
pub fn key(_vk: u16) {}

#[cfg(windows)]
pub fn ui_lang_is_spanish() -> bool {
    // The primary language of the user's UI language: LANG_SPANISH = 0x0a.
    unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == 0x0a }
}

#[cfg(not(windows))]
pub fn ui_lang_is_spanish() -> bool {
    std::env::var("LANG").is_ok_and(|l| l.starts_with("es"))
}
