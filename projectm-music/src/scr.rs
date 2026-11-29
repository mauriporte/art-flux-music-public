// projectM.scr: Windows lists screensavers from System32, where projectM's DLLs and presets are not. This small
// launcher runs the installed projectm-music.exe with the same arguments (/s, /c, /p) and waits for it.
#![windows_subsystem = "windows"]

fn main() {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return };
    let exe = std::path::Path::new(&base).join("Programs").join("ART projectM").join("projectm-music.exe");
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Ok(mut child) = std::process::Command::new(&exe).args(args).current_dir(exe.parent().unwrap()).spawn() {
        let _ = child.wait();
    }
}
