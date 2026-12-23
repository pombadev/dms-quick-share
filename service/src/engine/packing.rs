//! Quick Share only sends files, so folders go as zip files.

use std::fs::{self, DirBuilder, File, Metadata};
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, bail};
use chrono::{DateTime, Datelike, Local, Timelike};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Level 1 is faster, but makes files that can't be compressed 5% larger
const COMPRESSION_LEVEL: i64 = 2;
const COMPRESSED_ALREADY: [&str; 31] = [
    "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "mp4", "m4v", "mov", "mkv", "webm", "avi", "3gp",
    "mp3", "m4a", "aac", "ogg", "opus", "flac", "zip", "gz", "xz", "bz2", "zst", "7z", "rar", "apk", "jar", "docx",
];
const LARGE_FILE: u64 = 3 << 30;
const BUFFER_SIZE: usize = 256 * 1024;

fn outgoing() -> anyhow::Result<PathBuf> {
    Ok(dirs::cache_dir().context("There's no home folder")?.join("qshare/outgoing"))
}

/// Holds the zip files of one transfer and deletes them when dropped
pub struct Parcel {
    pub path: PathBuf,
}

impl Parcel {
    pub fn new(number: u64) -> anyhow::Result<Self> {
        let path = outgoing()?.join(format!("{}-{number}", std::process::id()));
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)
            .with_context(|| format!("Can't make {}", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for Parcel {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.path) {
            log::warn!("Couldn't delete {}: {e}", self.path.display());
        }
    }
}

/// Deletes what engines that were killed couldn't
pub fn delete_leftovers() {
    let Ok(parcels) = outgoing().and_then(|it| Ok(fs::read_dir(it)?)) else { return };
    for parcel in parcels.flatten() {
        let name = parcel.file_name();
        let owner = name.to_str().and_then(|it| it.split_once('-')).and_then(|(pid, _)| pid.parse::<u32>().ok());
        let is_abandoned =
            owner.is_some_and(|it| it == std::process::id() || !Path::new(&format!("/proc/{it}")).exists());
        if is_abandoned && let Err(e) = fs::remove_dir_all(parcel.path()) {
            log::warn!("Couldn't delete {}: {e}", parcel.path().display());
        }
    }
}

pub fn is_folder(file: &str) -> bool {
    Path::new(file).is_dir()
}

/// Returns the same list with a zip file in place of each folder.
pub fn pack_folders(
    files: &[String],
    parcel: &Path,
    stop: &AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> anyhow::Result<Vec<String>> {
    let own_folder = parcel.parent().and_then(|it| it.metadata().ok()).map(|it| (it.dev(), it.ino()));
    let mut folders = vec![];
    for (i, file) in files.iter().enumerate().filter(|(_, it)| is_folder(it)) {
        folders.push((i, Folder::list(Path::new(file), own_folder, stop)?));
    }
    let total = folders.iter().map(|(_, it)| it.size()).sum();
    let mut done = 0;
    let mut packed = files.to_vec();
    for (i, folder) in folders {
        // Two folders may have the same name
        let place = parcel.join(i.to_string());
        fs::create_dir(&place)?;
        let archive = place.join(format!("{}.zip", folder.name));
        folder
            .pack(&archive, stop, |count| {
                done += count;
                on_progress(done, total);
            })
            .with_context(|| format!("Couldn't zip {}", folder.name))?;
        packed[i] = archive.into_os_string().into_string().ok().context("The cache folder has an unreadable name")?;
    }
    Ok(packed)
}

struct Entry {
    path: PathBuf,
    name: String,
    metadata: Metadata,
}

struct Folder {
    name: String,
    entries: Vec<Entry>,
}

impl Folder {
    fn list(folder: &Path, skipped: Option<(u64, u64)>, stop: &AtomicBool) -> anyhow::Result<Self> {
        let name = folder.file_name().context("This folder can't be sent")?.to_string_lossy().into_owned();
        let is_wanted = |entry: &walkdir::DirEntry| {
            !entry.file_type().is_dir() || entry.metadata().map_or(true, |it| Some((it.dev(), it.ino())) != skipped)
        };
        let mut entries = vec![];
        // Links aren't followed: one to a parent or to / would pull in far more than was picked
        for entry in WalkDir::new(folder).sort_by_file_name().into_iter().filter_entry(is_wanted) {
            check(stop)?;
            let entry = entry.with_context(|| format!("Can't read all of {name}"))?;
            let inside = entry.path().strip_prefix(folder)?.to_string_lossy();
            entries.push(Entry {
                name: if inside.is_empty() { name.clone() } else { format!("{name}/{inside}") },
                metadata: if entry.depth() == 0 { folder.metadata()? } else { entry.metadata()? },
                path: entry.into_path(),
            });
        }
        Ok(Self { name, entries })
    }

    fn size(&self) -> u64 {
        self.entries.iter().filter(|it| it.metadata.is_file()).map(|it| it.metadata.len()).sum()
    }

    fn pack(&self, archive: &Path, stop: &AtomicBool, mut on_written: impl FnMut(u64)) -> anyhow::Result<()> {
        let mut zip = ZipWriter::new(BufWriter::with_capacity(BUFFER_SIZE, File::create_new(archive)?));
        let mut buffer = vec![0; BUFFER_SIZE];
        for Entry { path, name, metadata } in &self.entries {
            check(stop)?;
            let options = options(path, metadata);
            if metadata.is_dir() {
                zip.add_directory(name.as_str(), options)?;
            } else if metadata.is_symlink() {
                zip.add_symlink(name.as_str(), fs::read_link(path)?.to_string_lossy(), options)?;
            } else if metadata.is_file() {
                let file = File::open(path).with_context(|| format!("Can't read {}", path.display()))?;
                // It may still be growing
                let mut content = BufReader::new(file).take(metadata.len());
                zip.start_file(name.as_str(), options)?;
                loop {
                    check(stop)?;
                    let count = content.read(&mut buffer)?;
                    if count == 0 {
                        break;
                    }
                    zip.write_all(&buffer[..count])?;
                    on_written(count as u64);
                }
            }
        }
        zip.finish()?.flush()?;
        Ok(())
    }
}

fn check(stop: &AtomicBool) -> anyhow::Result<()> {
    if stop.load(Ordering::Relaxed) {
        bail!("Cancelled");
    }
    Ok(())
}

fn is_compressed(path: &Path) -> bool {
    let extension = path.extension().and_then(|it| it.to_str()).unwrap_or_default();
    COMPRESSED_ALREADY.iter().any(|it| it.eq_ignore_ascii_case(extension))
}

fn options(path: &Path, metadata: &Metadata) -> SimpleFileOptions {
    let (method, level) = if is_compressed(path) {
        (CompressionMethod::Stored, None)
    } else {
        (CompressionMethod::Deflated, Some(COMPRESSION_LEVEL))
    };
    let options = SimpleFileOptions::default()
        .compression_method(method)
        .compression_level(level)
        .unix_permissions(metadata.permissions().mode())
        .large_file(metadata.len() > LARGE_FILE);
    match metadata.modified().ok().and_then(|it| zip_time(it.into())) {
        Some(time) => options.last_modified_time(time),
        None => options,
    }
}

/// None before 1980, which zip files can't express
fn zip_time(time: DateTime<Local>) -> Option<zip::DateTime> {
    let part = |it: u32| u8::try_from(it).ok();
    zip::DateTime::from_date_and_time(
        u16::try_from(time.year()).ok()?,
        part(time.month())?,
        part(time.day())?,
        part(time.hour())?,
        part(time.minute())?,
        part(time.second())?,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn folders_become_zip_files_and_files_stay() {
        let home = tempfile::tempdir().unwrap();
        let trip = home.path().join("Trip ü");
        fs::create_dir_all(trip.join("day 1/empty")).unwrap();
        fs::write(trip.join("day 1/a.txt"), "hello ".repeat(100_000)).unwrap();
        fs::write(trip.join(".hidden"), "x").unwrap();
        fs::write(trip.join("b.JPG"), "x".repeat(1000)).unwrap();
        symlink("/", trip.join("everything")).unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(trip.join("socket")).unwrap();
        let parcel = trip.join("outgoing/parcel");
        fs::create_dir_all(&parcel).unwrap();
        let note = home.path().join("note.txt");
        fs::write(&note, "n").unwrap();

        let files = [&note, &trip].map(|it| it.to_str().unwrap().to_owned());
        let mut last = (0, 0);
        let packed =
            pack_folders(&files, &parcel, &AtomicBool::new(false), |done, total| last = (done, total)).unwrap();
        assert_eq!(packed[0], files[0]);
        assert_eq!(Path::new(&packed[1]).file_name().unwrap(), "Trip ü.zip");
        assert_eq!(last, (601_001, 601_001));

        let mut zip = zip::ZipArchive::new(File::open(&packed[1]).unwrap()).unwrap();
        let mut names: Vec<_> = zip.file_names().map(|it| it.unwrap().into_owned()).collect();
        names.sort();
        let expected =
            ["Trip ü/", "Trip ü/.hidden", "Trip ü/b.JPG", "Trip ü/day 1/", "Trip ü/day 1/a.txt", "Trip ü/day 1/empty/", "Trip ü/everything"];
        assert_eq!(names, expected);
        let mut text = String::new();
        zip.by_name("Trip ü/day 1/a.txt").unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "hello ".repeat(100_000));
        assert_eq!(zip.by_name("Trip ü/b.JPG").unwrap().compressed_size(), 1000);
        assert!(zip.by_name("Trip ü/everything").unwrap().is_symlink());
    }

    #[test]
    fn packing_can_be_stopped() {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir(home.path().join("x")).unwrap();
        let folder = home.path().join("x").to_str().unwrap().to_owned();
        assert!(pack_folders(&[folder], home.path(), &AtomicBool::new(true), |_, _| ()).is_err());
    }
}
