//! Window preferences, kept as `key=value` lines in %APPDATA%\ART\flux-music.txt.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lang {
    Auto,
    En,
    Es,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub lang: Lang,
    pub on_top: bool,
    pub borderless: bool,
    pub low_power: bool,
    /// Outer position and inner size in physical pixels, from the last run.
    pub rect: Option<[i32; 4]>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { lang: Lang::Auto, on_top: false, borderless: false, low_power: false, rect: None }
    }
}

fn path() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    let base = std::path::PathBuf::from(std::env::var_os("APPDATA")?);
    #[cfg(not(windows))]
    let base = std::path::Path::new(&std::env::var_os("HOME")?).join(".config");
    Some(base.join("ART").join("flux-music.txt"))
}

impl Prefs {
    pub fn spanish(&self) -> bool {
        match self.lang {
            Lang::Es => true,
            Lang::En => false,
            #[cfg(windows)]
            Lang::Auto => crate::win::system_is_spanish(),
            #[cfg(not(windows))]
            Lang::Auto => std::env::var("LANG").is_ok_and(|l| l.starts_with("es")),
        }
    }

    pub fn parse(text: &str) -> Prefs {
        let mut p = Prefs::default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let (k, v) = (k.trim(), v.trim());
            match k {
                "lang" => p.lang = match v { "en" => Lang::En, "es" => Lang::Es, _ => Lang::Auto },
                "on_top" => p.on_top = v == "1",
                "borderless" => p.borderless = v == "1",
                "low_power" => p.low_power = v == "1",
                "rect" => {
                    let n: Vec<i32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    p.rect = (n.len() == 4 && n[2] > 0 && n[3] > 0).then(|| [n[0], n[1], n[2], n[3]]);
                }
                _ => (),
            }
        }
        p
    }

    pub fn to_text(&self) -> String {
        let lang = match self.lang { Lang::Auto => "auto", Lang::En => "en", Lang::Es => "es" };
        let b = |v: bool| if v { 1 } else { 0 };
        let mut s = format!("lang={lang}\non_top={}\nborderless={}\nlow_power={}\n", b(self.on_top), b(self.borderless), b(self.low_power));
        if let Some([x, y, w, h]) = self.rect {
            s += &format!("rect={x},{y},{w},{h}\n");
        }
        s
    }

    pub fn load() -> Prefs {
        path().and_then(|p| std::fs::read_to_string(p).ok()).map_or_else(Prefs::default, |t| Prefs::parse(&t))
    }

    pub fn save(&self) {
        if let Some(p) = path() {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            if let Err(e) = std::fs::write(&p, self.to_text()) {
                log::warn!("cannot save {}: {e}", p.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let p = Prefs { lang: Lang::Es, on_top: true, borderless: true, low_power: false, rect: Some([-10, 20, 800, 600]) };
        assert_eq!(Prefs::parse(&p.to_text()), p);
        assert_eq!(Prefs::parse("rect=1,2,0,4\njunk"), Prefs::default());
    }
}
