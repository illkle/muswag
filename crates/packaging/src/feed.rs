//! Update metadata for installations predating the signed SHA256SUMS feed.
use anyhow::{Result, ensure};
use base64::prelude::*;
use blake2::{Blake2b, Digest, digest::consts::U18};
use flate2::{
    Compression,
    write::{DeflateEncoder, GzEncoder},
};
use ring::digest::{SHA512, digest};
use semver::Version;
use serde_json::json;
use std::{fs, io::Write, path::Path};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

// Version 2 readers use explicit block sizes. Fixed boundaries also work with
// older, variable-length maps. Unmatched blocks are downloaded in full.
fn blockmap(bytes: &[u8]) -> Vec<u8> {
    let mut checksums = Vec::new();
    let mut sizes = Vec::new();
    for block in bytes.chunks(32 * 1024) {
        checksums.push(BASE64_STANDARD.encode(Blake2b::<U18>::digest(block)));
        sizes.push(block.len());
    }
    json!({
        "version": "2",
        "files": [{"name": "file", "offset": 0, "checksums": checksums, "sizes": sizes}]
    })
    .to_string()
    .into_bytes()
}

pub fn write(dir: &Path, version: &Version, suffix: &str, files: &[&str]) -> Result<()> {
    let channel = if version.pre.is_empty() {
        "latest"
    } else {
        "nightly"
    };
    let manifest = format!("{channel}{suffix}");
    let mut yaml = format!("version: {version}\nfiles:\n");
    let mut primary = String::new();
    for name in files {
        let path = dir.join(name);
        let mut bytes = fs::read(&path)?;
        let mut extra = String::new();
        if name.ends_with(".exe")
            || (version.pre.is_empty() && (name.ends_with(".zip") || name.ends_with(".dmg")))
        {
            let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
            gzip.write_all(&blockmap(&bytes))?;
            fs::write(dir.join(format!("{name}.blockmap")), gzip.finish()?)?;
        } else if name.ends_with(".AppImage") {
            // The Linux updater reads a raw deflate stream and a big-endian
            // length from EOF. Include both in the published size and digest.
            let mut deflate = DeflateEncoder::new(Vec::new(), Compression::default());
            deflate.write_all(&blockmap(&bytes))?;
            let map = deflate.finish()?;
            let size = u32::try_from(map.len())?;
            bytes.extend(map);
            bytes.extend(size.to_be_bytes());
            fs::write(&path, &bytes)?;
            extra = format!("    blockMapSize: {size}\n");
        }
        ensure!(
            !bytes.is_empty() && bytes.len() <= 128 * 1024 * 1024,
            "invalid updater payload size for {name}"
        );
        let sha = BASE64_STANDARD.encode(digest(&SHA512, &bytes));
        yaml.push_str(&format!(
            "  - url: {name}\n    sha512: {sha}\n    size: {}\n{extra}",
            bytes.len()
        ));
        if primary.is_empty() {
            primary = format!("path: {name}\nsha512: {sha}\n");
        }
    }
    let date = OffsetDateTime::now_utc().format(&Rfc3339)?;
    fs::write(
        dir.join(manifest),
        format!("{yaml}{primary}releaseDate: '{date}'\n"),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::{DeflateDecoder, GzDecoder};
    use serde_json::Value;

    #[test]
    fn stable_feeds_use_latest_and_include_mac_blockmaps() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let version = Version::parse("0.6.0")?;
        for (suffix, files) in [
            (".yml", &["setup.exe"][..]),
            ("-linux.yml", &["app.AppImage", "app.deb"]),
            ("-mac.yml", &["app.zip", "app.dmg"]),
        ] {
            for file in files {
                fs::write(dir.join(file), b"fixture")?;
            }
            write(dir, &version, suffix, files)?;
            let yaml = fs::read_to_string(dir.join(format!("latest{suffix}")))?;
            assert!(yaml.starts_with("version: 0.6.0\n"));
            assert!(yaml.contains(&format!("path: {}\n", files[0])));
            assert!(!dir.join(format!("nightly{suffix}")).exists());
        }
        for file in ["app.zip", "app.dmg", "setup.exe"] {
            let map: Value = serde_json::from_reader(GzDecoder::new(fs::File::open(
                dir.join(format!("{file}.blockmap")),
            )?))?;
            assert_eq!(map["files"][0]["sizes"], json!([7]));
        }
        Ok(())
    }

    #[test]
    fn legacy_clients_can_read_both_blockmap_formats() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let version = Version::parse("0.6.0-nightly.20261224.1")?;
        for file in ["setup.exe", "app.AppImage", "app.deb"] {
            fs::write(dir.join(file), b"fixture")?;
        }
        write(dir, &version, ".yml", &["setup.exe"])?;
        write(dir, &version, "-linux.yml", &["app.AppImage", "app.deb"])?;
        let win: Value = serde_json::from_reader(GzDecoder::new(fs::File::open(
            dir.join("setup.exe.blockmap"),
        )?))?;
        assert_eq!(win["version"], "2");
        assert_eq!(win["files"][0]["checksums"][0], "B2dTcymqumDIU7dIgeR5e2hY");
        assert_eq!(win["files"][0]["sizes"], json!([7]));
        assert_eq!(fs::read(dir.join("setup.exe"))?, b"fixture");

        let image = fs::read(dir.join("app.AppImage"))?;
        let end = image.len() - 4;
        let size = u32::from_be_bytes(image[end..].try_into()?) as usize;
        assert_eq!(&image[..end - size], b"fixture");
        let embedded: Value =
            serde_json::from_reader(DeflateDecoder::new(&image[end - size..end]))?;
        assert_eq!(embedded, win);
        let yaml = fs::read_to_string(dir.join("nightly-linux.yml"))?;
        let hash = BASE64_STANDARD.encode(digest(&SHA512, &image));
        assert!(yaml.contains(&format!("size: {}\n    blockMapSize: {size}", image.len())));
        assert!(yaml.contains(&format!("path: app.AppImage\nsha512: {hash}\n")));
        assert!(yaml.contains("  - url: app.deb\n"));
        assert_eq!(fs::read(dir.join("app.deb"))?, b"fixture");
        Ok(())
    }
}
