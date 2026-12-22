use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use anyhow::Context;

use crate::api::HistoryEntry;
use crate::engine::protocol::{Content, Transfer};

const MAX_ENTRIES: usize = 200;

/// Past transfers, newest first
#[derive(Default)]
pub struct History {
    pub entries: Vec<HistoryEntry>,
}

fn file() -> anyhow::Result<PathBuf> {
    Ok(dirs::data_dir().context("There's no home folder")?.join("qshare/history.json"))
}

impl History {
    pub fn load() -> Self {
        let text = file().and_then(|it| Ok(std::fs::read_to_string(it)?)).unwrap_or_default();
        Self { entries: serde_json::from_str(&text).unwrap_or_default() }
    }

    pub fn add(&mut self, transfer: &Transfer, time: u64) {
        let last_id = self.entries.first().map_or(0, |it| it.id);
        self.entries.insert(0, HistoryEntry {
            id: last_id + 1,
            time,
            direction: transfer.direction,
            phase: transfer.phase,
            device: transfer.device.clone(),
            device_kind: transfer.device_kind,
            content: transfer.content,
            files: transfer.files.clone(),
            // For Wi-Fi this is the password
            text: if transfer.content == Content::Wifi { String::new() } else { transfer.text.clone() },
            ssid: transfer.ssid.clone(),
            total: transfer.total,
        });
        self.entries.truncate(MAX_ENTRIES);
        self.save();
    }

    /// Everything when there's no id
    pub fn forget(&mut self, id: Option<u64>) {
        self.entries.retain(|it| id.is_some_and(|wanted| it.id != wanted));
        self.save();
    }

    fn save(&self) {
        if let Err(e) = self.try_save() {
            log::warn!("Couldn't save the history: {e:#}");
        }
    }

    fn try_save(&self) -> anyhow::Result<()> {
        let file = file()?;
        if self.entries.is_empty() {
            return match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        std::fs::create_dir_all(file.parent().expect("it's in a folder"))?;
        let draft = file.with_extension("json.new");
        // It says who shared what, so nobody else gets to read it
        let mut output =
            std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&draft)?;
        output.write_all(&serde_json::to_vec(&self.entries)?)?;
        std::fs::rename(&draft, &file)?;
        Ok(())
    }
}
