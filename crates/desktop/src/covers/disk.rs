//! One entry per cover, including the thumbnail. Recency and freshness are
//! independent: reading a file must never extend its download lifetime.
use super::*;
use std::{collections::HashMap, time::SystemTime};

pub(super) const LIMIT: u64 = 512_000_000;
pub(crate) const LIFETIME: Duration = Duration::from_secs(7 * 86400);

struct Entry {
    bytes: u64,
    used: SystemTime,
}
#[derive(Default)]
struct Index {
    entries: HashMap<String, Entry>,
    bytes: u64,
    min_session: u64,
}

pub(super) struct Disk {
    dir: PathBuf,
    limit: u64,
    index: Mutex<Index>,
}

impl Disk {
    pub fn open(dir: PathBuf, limit: u64) -> Self {
        let mut index = Index::default();
        if let Ok(files) = fs::read_dir(&dir) {
            for file in files.flatten() {
                let name = file.file_name();
                let Some(name) = name.to_str() else { continue };
                let Some(key) = name
                    .strip_suffix("-400.png")
                    .or_else(|| name.strip_suffix("-96.png"))
                else {
                    continue;
                };
                if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                let Ok(meta) = file.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                let used = meta
                    .accessed()
                    .into_iter()
                    .chain(meta.modified())
                    .max()
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                let entry = index
                    .entries
                    .entry(key.to_owned())
                    .or_insert(Entry { bytes: 0, used });
                entry.used = entry.used.max(used);
                entry.bytes += meta.len();
                index.bytes += meta.len();
            }
        }
        let disk = Self {
            dir,
            limit,
            index: Mutex::new(index),
        };
        disk.trim(&mut disk.index.lock().unwrap(), limit);
        disk
    }
    pub fn file(&self, key: &str, side: u32) -> PathBuf {
        self.dir.join(format!("{key}-{side}.png"))
    }

    pub fn read(&self, key: &str, side: u32) -> Option<(RgbaImage, Duration)> {
        let path = self.file(key, side);
        let mut file = fs::File::open(path).ok()?;
        let modified = file.metadata().ok()?.modified().ok()?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut bytes).ok()?;
        let image = decode(&bytes)?;
        if let Some(entry) = self.index.lock().unwrap().entries.get_mut(key) {
            entry.used = SystemTime::now();
        }
        let age = modified.elapsed().unwrap_or(LIFETIME);
        Some((image, LIFETIME.saturating_sub(age)))
    }

    // Encode outside the lock. Commit and evict serially, never holding the
    // index while downloading or decoding artwork.
    pub fn save(
        &self,
        key: &str,
        session: u64,
        side: u32,
        img: &RgbaImage,
        remaining: Duration,
    ) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        img.write_to(&mut tmp, image::ImageFormat::Png)
            .map_err(std::io::Error::other)?;
        tmp.as_file()
            .set_modified(SystemTime::now() - LIFETIME.saturating_sub(remaining))?;
        let mut index = self.index.lock().unwrap();
        if session < index.min_session {
            return Ok(());
        }
        let thumb = self.file(key, 96);
        let full = self.file(key, 400);
        if side == 400 {
            // A new full-size download supersedes any previous thumbnail.
            remove(&thumb)?;
        }
        tmp.persist(self.file(key, side))?;
        let bytes = [thumb, full]
            .iter()
            .filter_map(|path| fs::metadata(path).ok())
            .map(|m| m.len())
            .sum();
        let old = index.entries.insert(
            key.to_owned(),
            Entry {
                bytes,
                used: SystemTime::now(),
            },
        );
        index.bytes = index.bytes - old.map_or(0, |e| e.bytes) + bytes;
        if index.bytes > self.limit {
            self.trim(&mut index, self.limit * 9 / 10);
        }
        Ok(())
    }

    pub fn clear(&self, session: u64) -> bool {
        let mut index = self.index.lock().unwrap();
        index.min_session = index.min_session.max(session + 1);
        self.trim(&mut index, 0);
        index.entries.is_empty()
    }

    fn trim(&self, index: &mut Index, target: u64) {
        if index.bytes <= target && target > 0 {
            return;
        }
        let mut keys: Vec<_> = index
            .entries
            .iter()
            .map(|(key, e)| (e.used, key.clone()))
            .collect();
        keys.sort_unstable();
        for (_, key) in keys {
            if index.bytes <= target && target > 0 {
                break;
            }
            if remove(&self.file(&key, 96)).is_ok() && remove(&self.file(&key, 400)).is_ok() {
                index.bytes -= index.entries.remove(&key).unwrap().bytes;
            }
        }
    }
}

fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "cccccccccccccccccccccccccccccccc";

    #[test]
    fn trims_old_pairs_on_open_and_respects_reads_and_clear() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let image = RgbaImage::new(8, 8);
        let disk = Disk::open(dir.path().into(), LIMIT);
        for id in [A, B, C] {
            for side in [400, 96] {
                disk.save(id, 0, side, &image, LIFETIME)?;
                let time = SystemTime::now() - Duration::from_secs(if id == A { 600 } else { 300 });
                fs::File::options()
                    .write(true)
                    .open(disk.file(id, side))?
                    .set_times(fs::FileTimes::new().set_accessed(time).set_modified(time))?;
            }
        }
        let bytes = disk.file(A, 400).metadata()?.len();
        let disk = Disk::open(dir.path().into(), bytes * 4);
        assert!(!disk.file(A, 96).exists() && !disk.file(A, 400).exists());
        disk.read(B, 96).unwrap();
        disk.save(A, 1, 400, &image, LIFETIME)?;
        assert!(disk.file(B, 400).exists() && disk.file(B, 96).exists());
        assert!(!disk.file(C, 96).exists() && !disk.file(C, 400).exists());
        assert!(disk.index.lock().unwrap().bytes <= bytes * 4);
        assert!(disk.clear(1));
        disk.save(C, 1, 400, &image, LIFETIME)?;
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        disk.save(C, 2, 400, &image, LIFETIME)?;
        assert!(disk.file(C, 400).exists());
        Ok(())
    }
}
