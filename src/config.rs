//! `~/.config/dict8/config`: `key = value` lines, then an optional `[replace]` section.
use std::{env, fs, path::PathBuf, time::Duration};

pub struct Config {
    pub hotkey: u32,
    pub model_dir: PathBuf,
    pub threads: i32,
    pub unload_after: Duration,
    pub type_delay: Duration,
    pub replace: Vec<(String, String)>,
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(fallback))
        .join("dict8")
}

impl Config {
    pub fn load() -> Result<Self, String> {
        let path = xdg("XDG_CONFIG_HOME", ".config").join("config");
        let text = fs::read_to_string(&path).unwrap_or_default();
        Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn parse(text: &str) -> Result<Self, String> {
        let mut c = Config {
            hotkey: keysym("Control_R").unwrap(),
            model_dir: xdg("XDG_DATA_HOME", ".local/share").join("model"),
            threads: 2,
            unload_after: Duration::from_secs(600),
            type_delay: Duration::from_millis(3),
            replace: Vec::new(),
        };
        let mut in_replace = false;
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line == "[replace]" {
                in_replace = true;
                continue;
            }
            let err = |what: &str| format!("line {}: {what}: {line}", i + 1);
            let (k, v) = line.split_once('=').ok_or_else(|| err("expected key = value"))?;
            let (k, v) = (k.trim(), v.trim());
            if in_replace {
                c.replace.push((k.into(), v.into()));
                continue;
            }
            let num = || v.parse::<u32>().map_err(|_| err("expected a number"));
            match k {
                "hotkey" => c.hotkey = keysym(v).ok_or_else(|| err("unknown key"))?,
                "model_dir" => c.model_dir = v.into(),
                "threads" => c.threads = num()?.clamp(1, 64) as i32,
                "unload_after" => c.unload_after = Duration::from_secs(num()?.into()),
                "type_delay_ms" => c.type_delay = Duration::from_millis(num()?.into()),
                _ => return Err(err("unknown setting")),
            }
        }
        Ok(c)
    }
}

/// X keysyms for keys that make sense as a push-to-talk key.
fn keysym(name: &str) -> Option<u32> {
    Some(match name {
        "Control_R" => 0xffe4,
        "Control_L" => 0xffe3,
        "Alt_R" => 0xffea,
        "AltGr" => 0xfe03,
        "Super_R" => 0xffec,
        "Menu" => 0xff67,
        "Pause" => 0xff13,
        "Scroll_Lock" => 0xff14,
        "Insert" => 0xff63,
        _ => {
            let n: u32 = name.strip_prefix('F')?.parse().ok()?;
            (1..=24).contains(&n).then_some(0xffbd + n)?
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_settings_and_replacements() {
        let c = Config::parse("# hi\nhotkey = F9\nthreads=1\n\n[replace]\njet boost = Jetboost\n").unwrap();
        assert_eq!((c.hotkey, c.threads), (0xffc6, 1));
        assert_eq!(c.replace, [("jet boost".to_string(), "Jetboost".to_string())]);
    }

    #[test]
    fn rejects_typos() {
        assert!(Config::parse("hotkey = F99").is_err());
        assert!(Config::parse("hotky = F9").is_err());
        assert!(Config::parse("threads = two").is_err());
    }
}
