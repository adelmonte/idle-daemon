use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Config {
    #[serde(default)]
    pub timeout: Vec<Timeout>,
    pub before_sleep: Option<String>,
    pub after_resume: Option<String>,
    pub lock: Option<String>,
    pub unlock: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timeout {
    pub seconds: u32,
    pub idle: Option<String>,
    pub resume: Option<String>,
}

impl Config {
    pub fn wants_sleep(&self) -> bool {
        self.before_sleep.is_some() || self.after_resume.is_some()
    }

    pub fn wants_session(&self) -> bool {
        self.lock.is_some() || self.unlock.is_some()
    }
}

pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("idle-daemon/config.toml")
}

pub fn load(path: Option<&Path>) -> Result<Config, String> {
    let path = path.map(Path::to_path_buf).unwrap_or_else(default_path);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn parse(text: &str) -> Result<Config, String> {
    let mut cfg: Config = toml::from_str(text).map_err(|e| e.to_string())?;

    let blank = |s: &mut Option<String>| {
        if s.as_deref().is_some_and(|c| c.trim().is_empty()) {
            *s = None;
        }
    };
    for opt in [&mut cfg.before_sleep, &mut cfg.after_resume, &mut cfg.lock, &mut cfg.unlock] {
        blank(opt);
    }
    for (i, t) in cfg.timeout.iter_mut().enumerate() {
        blank(&mut t.idle);
        blank(&mut t.resume);
        if t.seconds == 0 {
            return Err(format!("timeout {}: seconds must be at least 1", i + 1));
        }
        if t.idle.is_none() && t.resume.is_none() {
            return Err(format!("timeout {}: needs an idle or resume command", i + 1));
        }
    }

    if cfg.timeout.is_empty() && !cfg.wants_sleep() && !cfg.wants_session() {
        return Err("nothing to do: no timeouts or hooks are set".into());
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full() {
        let cfg = parse(
            r#"
            before-sleep = "lock"
            after-resume = ""
            [[timeout]]
            seconds = 60
            idle = "dim"
            resume = "undim"
            [[timeout]]
            seconds = 300
            idle = "off"
            "#,
        )
        .unwrap();
        assert_eq!(cfg.timeout.len(), 2);
        assert_eq!(cfg.timeout[0].resume.as_deref(), Some("undim"));
        assert!(cfg.timeout[1].resume.is_none());
        assert_eq!(cfg.before_sleep.as_deref(), Some("lock"));
        assert!(cfg.after_resume.is_none());
        assert!(cfg.wants_sleep());
        assert!(!cfg.wants_session());
    }

    #[test]
    fn rejects() {
        assert!(parse("").is_err());
        assert!(parse("[[timeout]]\nseconds = 0\nidle = \"x\"").is_err());
        assert!(parse("[[timeout]]\nseconds = 5").is_err());
        assert!(parse("[[timeout]]\nseconds = 5\nidle = \"x\"\nwat = 1").is_err());
        assert!(parse("befor-sleep = \"x\"").is_err());
    }
}
