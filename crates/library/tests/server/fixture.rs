//! Disposable, loopback-only Subsonic servers. No mounts into the host music
//! library or the shared Docker engine's filesystem.
use anyhow::{Context, Result, bail, ensure};
use muswag_library::{Client, Credentials};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

const LMS_IMAGE: &str = "epoupon/lms:3.84.0";

fn docker(args: &[&str]) -> Result<String> {
    let output = Command::new("docker").args(args).output()?;
    ensure!(
        output.status.success(),
        "docker {} failed: {}",
        args[0],
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

pub struct Container(String);
impl Drop for Container {
    fn drop(&mut self) {
        let _ = docker(&["rm", "-fv", &self.0]);
    }
}
impl Container {
    fn copy(&self, local: &Path, destination: &str) -> Result<()> {
        docker(&[
            "cp",
            local.to_str().context("fixture path")?,
            &format!("{}:{destination}", self.0),
        ])?;
        Ok(())
    }
    fn start(&self, port: &str) -> Result<String> {
        docker(&["start", &self.0])?;
        let addr = docker(&["port", &self.0, port])?;
        ensure!(addr.starts_with("127.0.0.1:"), "not a loopback fixture");
        let url = format!("http://{addr}");
        wait("server startup", || {
            ureq::get(format!(
                "{url}/rest/ping.view?f=json&v=1.16.1&c=muswag-tests"
            ))
            .call()
            .ok()
            .and_then(|mut response| response.body_mut().read_json::<Value>().ok())
            .is_some_and(|body| body["subsonic-response"].is_object())
        })?;
        Ok(url)
    }
    // LMS's Web UI normally creates the user, API key and music library.
    // Seed its own initialized database on the host while the server is stopped.
    fn configure_lms(&self, dir: &Path, account: &str, key: &str) -> Result<()> {
        docker(&["stop", &self.0])?;
        let db_path = dir.join("lms.db");
        docker(&[
            "cp",
            &format!("{}:/var/lms/lms.db", self.0),
            db_path.to_str().context("db path")?,
        ])?;
        {
            let db = rusqlite::Connection::open(&db_path)?;
            db.execute_batch(
                "PRAGMA journal_mode=DELETE;
                 INSERT INTO media_library(version,path,name) VALUES(0,'/music','Music');",
            )?;
            // The final two backend masks must be empty. Local feedback
            // and listen storage work without any external service configured.
            db.execute("INSERT INTO user(version,type,login_name,bcrypt_round_count,password_salt,password_hash,
                    subsonic_enable_transcoding_by_default,subsonic_default_transcode_format,subsonic_default_transcode_bitrate,
                    subsonic_artist_list_mode,ui_theme,ui_artist_release_sort_method,ui_enable_inline_artist_relationships,
                    ui_inline_artist_relationships,feedback_backends,scrobbling_backends,listenbrainz_token,lastfm_api_key,
                    lastfm_api_secret,lastfm_session_key)
                    VALUES(0,1,?,12,'','',0,2,128000,0,1,8,0,0,0,0,'','','','')",[account])?;
            db.execute("INSERT INTO auth_token(version,domain,value,use_count,user_id) VALUES(0,'subsonic',?,0,?)", rusqlite::params![key,db.last_insert_rowid()])?;
        }
        #[cfg(unix)]
        {
            use std::{fs, os::unix::fs::PermissionsExt};
            fs::set_permissions(&db_path, fs::Permissions::from_mode(0o666))?;
        }
        self.copy(&db_path, "/var/lms/lms.db")?;
        // Docker Desktop copies Windows files as root with mode 0755. Restore
        // the owner while LMS is stopped so it can reopen its SQLite database.
        #[cfg(windows)]
        docker(&[
            "run",
            "--rm",
            "--volumes-from",
            &self.0,
            "--user",
            "root",
            "--entrypoint",
            "chown",
            LMS_IMAGE,
            "lms:lms",
            "/var/lms/lms.db",
        ])?;
        Ok(())
    }
}

fn wait(label: &str, mut ready: impl FnMut() -> bool) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(120);
    while !ready() {
        ensure!(Instant::now() < until, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(400));
    }
    Ok(())
}

fn generate(dir: &Path) -> Result<()> {
    std::fs::create_dir(dir)?;
    let ffmpeg = |args: &[&str]| -> Result<()> {
        ensure!(
            Command::new("ffmpeg")
                .current_dir(dir)
                .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"])
                .args(args)
                .status()?
                .success(),
            "generating music fixture failed"
        );
        Ok(())
    };
    ffmpeg(&[
        "color=c=blue:s=128x128",
        "-frames:v",
        "1",
        "-threads",
        "1",
        "cover.png",
    ])?;
    for index in 1..=4 {
        ffmpeg(&[
            // The final track crosses the minimum scrobble duration.
            if index == 4 {
                "sine=frequency=440:duration=32"
            } else {
                "sine=frequency=440:duration=14"
            },
            "-metadata",
            "album=Fixture",
            "-metadata",
            "artist=Local Artist",
            "-metadata",
            &format!("track={index}"),
            "-metadata",
            &format!("title=Song {index}"),
            "-c:a",
            "flac",
            &format!("{index}.flac"),
        ])?;
    }
    Ok(())
}

pub fn start(server: &str) -> Result<(Container, Client, String)> {
    let dir = tempfile::tempdir()?;
    let music = dir.path().join("Fixture");
    generate(&music)?;
    let (image, port) = match server {
        "navidrome" => ("deluan/navidrome:0.66.0", "4533"),
        "gonic" => ("sentriz/gonic:v0.23.0", "80"),
        "lms" => (LMS_IMAGE, "5082"),
        _ => bail!("expected navidrome, gonic or lms"),
    };
    let account = "admin";
    let key = if server == "gonic" {
        account.to_owned()
    } else {
        format!("{:032x}", rand::random::<u128>())
    };
    let bind = format!("127.0.0.1::{port}");
    let mut args = vec!["create", "-p", &bind];
    if server == "navidrome" {
        args.extend([
            "-e",
            "ND_ENABLEINSIGHTSCOLLECTOR=false",
            "-e",
            "ND_SCANNER_SCANONSTARTUP=false",
            "-e",
            "ND_SCANNER_SCHEDULE=0",
        ]);
    } else if server == "gonic" {
        args.extend(["--tmpfs", "/playlists"]);
    }
    args.push(image);
    let container = Container(docker(&args)?);
    let mut url = container.start(port)?;
    if server == "lms" {
        container.configure_lms(dir.path(), account, &key)?;
        url = container.start(port)?;
    }
    if server == "navidrome" {
        ureq::post(format!("{url}/auth/createAdmin"))
            .send_json(json!({"username":account,"password":key}))?;
    }
    let client = Client::new(Credentials::new(&url, account, &key)?)?;
    client.ping()?;
    docker(&[
        "exec",
        "--user",
        "root",
        &container.0,
        "mkdir",
        "-p",
        "/music",
    ])?;
    container.copy(&music, "/music/Fixture")?;
    let call = |method: &str| -> Result<Value> {
        let salt = format!("{:016x}", rand::random::<u64>());
        let signed = format!("{:x}", md5::compute(format!("{key}{salt}")));
        let mut response = ureq::post(format!("{url}/rest/{method}.view")).send_form([
            ("u", account),
            ("s", salt.as_str()),
            ("t", signed.as_str()),
            ("v", "1.16.1"),
            ("c", "muswag-tests"),
            ("f", "json"),
            ("type", "alphabeticalByArtist"),
            ("fullScan", "true"),
        ])?;
        let mut payload: Value = response.body_mut().read_json()?;
        let body = payload["subsonic-response"].take();
        ensure!(body["status"] == "ok", "fixture {method} failed");
        Ok(body)
    };
    call("startScan")?;
    wait("fixture scan", || {
        call("getScanStatus").is_ok_and(|r| r["scanStatus"]["scanning"] == false)
            && call("getAlbumList2").is_ok_and(|r| r["albumList2"]["album"][0]["songCount"] == 4)
    })?;
    Ok((container, client, key))
}
