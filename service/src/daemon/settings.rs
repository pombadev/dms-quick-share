use std::path::PathBuf;

use anyhow::{Context, bail};
use serde_json::Value;

use crate::api::Settings;
use crate::engine::protocol::{Content, Transfer};

fn file() -> anyhow::Result<PathBuf> {
    Ok(dirs::config_dir().context("There's no home folder")?.join("qshare/settings.json"))
}

/// Settings that can't be read are kept aside rather than overwritten.
pub fn load() -> Settings {
    let Ok(file) = file() else { return Settings::default() };
    let Ok(text) = std::fs::read_to_string(&file) else { return Settings::default() };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        log::error!("{} can't be used: {e}", file.display());
        let _ = std::fs::rename(&file, file.with_extension("json.broken"));
        Settings::default()
    })
}

pub fn save(settings: &Settings) -> anyhow::Result<()> {
    let file = file()?;
    std::fs::create_dir_all(file.parent().expect("it's in a folder"))?;
    let draft = file.with_extension("json.new");
    std::fs::write(&draft, serde_json::to_string_pretty(settings)?)?;
    std::fs::rename(&draft, &file).with_context(|| format!("Couldn't save {}", file.display()))
}

impl Settings {
    pub fn changed_by(&self, changes: Value) -> anyhow::Result<Self> {
        let Value::Object(changes) = changes else { bail!("Settings must be a JSON object") };
        let mut all = serde_json::to_value(self)?;
        all.as_object_mut().expect("settings are an object").extend(changes);
        let settings: Self = serde_json::from_value(all)?;
        settings.download_folder()?;
        Ok(settings)
    }

    pub fn trusts(&self, transfer: &Transfer) -> bool {
        // Joining a network is never something to do unasked
        transfer.content != Content::Wifi
            && !transfer.hardware.is_empty()
            && self.trusted.iter().any(|it| it.name == transfer.device && it.hardware == transfer.hardware)
    }

    pub fn download_folder(&self) -> anyhow::Result<PathBuf> {
        let custom = self.download_dir.trim();
        let home = || dirs::home_dir().context("There's no home folder");
        let folder = match custom.strip_prefix('~') {
            _ if custom.is_empty() => match dirs::download_dir() {
                Some(folder) => folder,
                None => home()?.join("Downloads"),
            },
            Some("") => home()?,
            Some(rest) if rest.starts_with('/') => home()?.join(rest.trim_start_matches('/')),
            _ => PathBuf::from(custom),
        };
        if !folder.is_absolute() {
            bail!("The download folder must be a full path");
        }
        Ok(folder)
    }

    pub fn engine_args(&self) -> anyhow::Result<Vec<String>> {
        let folder = self.download_folder()?;
        let folder = folder.to_str().context("The download folder's name isn't readable text")?;
        let mut args = vec!["--dir".into(), folder.into(), "--port".into(), self.port.to_string()];
        let name = self.name.trim();
        if !name.is_empty() {
            args.extend(["--name".into(), name.into()]);
        }
        for interface in self.interfaces.split([',', ' ']).filter(|it| !it.is_empty()) {
            args.extend(["--interface".into(), interface.into()]);
        }
        if !self.bluetooth {
            args.push("--no-bluetooth".into());
        }
        Ok(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn changes_are_partial_and_checked() {
        let settings = Settings::default().changed_by(json!({"name": "Desk", "port": 0})).unwrap();
        assert_eq!((settings.name.as_str(), settings.port, settings.visible), ("Desk", 0, false));
        for bad in [
            json!({"port": 70000}),
            json!({"port": "9300"}),
            json!({"colour": "red"}),
            json!({"download_dir": "Downloads"}),
            json!([1]),
        ] {
            assert!(settings.changed_by(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn networks_can_be_separated_any_way() {
        let settings = Settings { interfaces: " wlan0, eth0".into(), ..Default::default() };
        let args = settings.engine_args().unwrap().join(" ");
        assert!(args.contains("--interface wlan0 --interface eth0"), "{args}");
        assert!(!Settings::default().engine_args().unwrap().contains(&"--interface".into()));
    }

    #[test]
    fn a_tilde_means_home() {
        let folder = |it: &str| Settings { download_dir: it.into(), ..Default::default() }.download_folder();
        let home = dirs::home_dir().unwrap();
        assert_eq!(folder("~/Stuff").unwrap(), home.join("Stuff"));
        assert_eq!(folder("~").unwrap(), home);
        assert!(folder("~someone/x").is_err());
    }
}
