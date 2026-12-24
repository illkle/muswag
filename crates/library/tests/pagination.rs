//! Exercise the full HTTP read and publication against an existing profile.
use anyhow::Result;
use muswag_library::{Change, Client, Credentials, Library, Playlist, Record, Snapshot};
use serde_json::json;
use std::time::Duration;
use tiny_http::{Response, Server};

#[test]
fn repeated_song_page_preserves_the_last_good_catalog() -> Result<()> {
    for repeated in [true, false] {
        let server = Server::http("127.0.0.1:0").unwrap();
        let client = Client::new(Credentials::new(
            &format!("http://{}", server.server_addr()),
            "fixture",
            "fixture",
        )?)?;
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        // Standalone songs cannot be recovered by the per-album fallback.
        db.replace(&Snapshot {
            songs: ["one", "two"]
                .map(|id| Record {
                    id: id.into(),
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        })?;
        db.save("server_scan", &"previous")?;
        let edit = Change {
            base: None,
            attempted: false,
            local: Some(Playlist {
                id: "local".into(),
                songs: vec!["two".into()],
                ..Default::default()
            }),
        };
        db.enqueue_edit(edit.clone(), None)?;
        let task = std::thread::spawn(move || {
            let mut replies = vec![
                (
                    "getScanStatus",
                    json!({"scanStatus":{"scanning":false,"lastScan":"new","count":2}}),
                ),
                ("getArtists", json!({"artists":{}})),
                ("getAlbumList2", json!({"albumList2":{}})),
                ("search3", json!({"searchResult3":{"song":[{"id":"one"}]}})),
            ];
            if repeated {
                replies.push(("search3", json!({"searchResult3":{"song":[{"id":"one"}]}})));
            } else {
                // A partially overlapping page can still advance the cursor.
                replies.push((
                    "search3",
                    json!({"searchResult3":{"song":[{"id":"one"},{"id":"three"}]}}),
                ));
                replies.push(("search3", json!({"searchResult3":{}})));
            }
            for (method, mut body) in replies {
                let req = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                assert!(req.url().starts_with(&format!("/rest/{method}.")));
                body["status"] = json!("ok");
                req.respond(Response::from_string(
                    json!({"subsonic-response":body}).to_string(),
                ))
                .unwrap();
            }
        });
        let result = db.sync_from(&client, |_| {});
        task.join().unwrap();
        drop(db);
        let db = Library::open(dir.path(), None)?;
        let saved: String = db.load("server_scan")?;
        let ids: Vec<_> = db
            .tracks(["one", "two", "three"])?
            .into_iter()
            .map(|t| t.id)
            .collect();
        if repeated {
            assert_eq!(ids, ["one", "two"]);
            assert_eq!(saved, "previous");
            assert!(result.is_err());
        } else {
            assert!(result?);
            assert_eq!(ids, ["one", "three"]);
            assert_ne!(saved, "previous");
        }
        assert_eq!(db.pending()?, [edit]);
    }
    Ok(())
}
