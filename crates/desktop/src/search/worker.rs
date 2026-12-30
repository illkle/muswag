//! Share one warm index between suggestions and the full results page.
use super::*;
use async_channel::{Receiver, Sender};
use muswag_library::{Library, Playlist, SearchResults};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, Weak},
};

pub(crate) enum Query {
    Quick(String),
    Page {
        generation: u64,
        query: String,
        kind: Option<Kind>,
        start: usize,
    },
}

struct Job {
    revision: u64,
    query: Query,
    playlists: Arc<[Playlist]>,
}

// Coalesce before sending, including while the reader is building an index.
// The mutex only protects the pending jobs, never a search or a database read.
struct Queries {
    pending: Arc<Mutex<VecDeque<Job>>>,
    wake: Sender<()>,
}

impl Queries {
    fn new() -> (Self, Receiver<()>) {
        let (wake, receive) = async_channel::bounded(1);
        (
            Self {
                pending: Default::default(),
                wake,
            },
            receive,
        )
    }

    fn submit(&self, next: Job) -> anyhow::Result<()> {
        let mut pending = self.pending.lock().unwrap();
        pending.retain(|job| {
            job.revision == next.revision
                && match (&job.query, &next.query) {
                    (Query::Quick(_), Query::Quick(_)) => false,
                    (
                        Query::Page {
                            generation, start, ..
                        },
                        Query::Page {
                            generation: g,
                            start: s,
                            ..
                        },
                    ) => generation == g && start != s,
                    _ => true,
                }
        });
        if matches!(next.query, Query::Quick(_)) {
            pending.push_front(next);
        } else {
            pending.push_back(next);
        }
        drop(pending);
        self.wake
            .force_send(())
            .map_err(|_| anyhow::anyhow!("Search stopped"))?;
        Ok(())
    }
}

struct Ranking {
    revision: u64,
    query: String,
    lists: Weak<[Playlist]>,
    results: SearchResults,
}

fn run(reader: &mut Library, rank: &mut Option<Ranking>, job: &Job) -> anyhow::Result<Event> {
    let Job {
        revision,
        query,
        playlists,
    } = job;
    match query {
        Query::Quick(query) => Ok(Event::Results(
            query.clone(),
            reader.search_with_playlists(query, playlists)?,
        )),
        Query::Page {
            generation,
            query,
            kind,
            start,
        } => {
            let lists = Arc::downgrade(playlists);
            if rank.as_ref().is_none_or(|r| {
                r.revision != *revision || r.query != *query || !r.lists.ptr_eq(&lists)
            }) {
                *rank = Some(Ranking {
                    revision: *revision,
                    query: query.clone(),
                    lists,
                    results: reader.search_all(query, playlists.clone())?,
                });
            }
            let (hits, total) =
                rank.as_ref()
                    .unwrap()
                    .results
                    .page(reader, *kind, *start, crate::PAGE)?;
            Ok(Event::Page(
                *generation,
                *start,
                Box::new(Page {
                    total,
                    rows: hits.into_iter().map(|h| SearchHit::from(h).item).collect(),
                    ..Default::default()
                }),
            ))
        }
    }
}

#[derive(Default)]
pub(crate) struct SearchWorker {
    revision: u64,
    generation: Option<i64>,
    queries: Option<Queries>,
}
impl SearchWorker {
    fn generation(db: &Library) -> Option<i64> {
        db.load("search_generation").ok().flatten()
    }

    pub fn invalidate(&mut self, db: &Library) {
        self.revision += 1;
        // Even a display-only change retires in-flight results. Keep the
        // reader warm if the underlying Tantivy generation is still current.
        if self.queries.is_some()
            && (self.generation.is_none() || self.generation != Self::generation(db))
        {
            self.queries = None;
        }
    }

    pub fn request(
        &mut self,
        db: &Library,
        replies: &Sender<Request>,
        query: Option<(Query, Arc<[Playlist]>)>,
    ) -> anyhow::Result<()> {
        if self.queries.as_ref().is_none_or(|q| q.wake.is_closed()) {
            let mut reader = db.search_reader()?;
            let (send, receive) = Queries::new();
            let pending = send.pending.clone();
            self.generation = Self::generation(db);
            let tx = replies.downgrade();
            std::thread::Builder::new()
                .name("library-search".into())
                .spawn(move || {
                    reader.prepare_search_with(|db| {
                        // The OS releases the writer's memory when the child
                        // exits. A failed launch falls back to this thread.
                        if !cfg!(test)
                            && let Ok(exe) = std::env::current_exe()
                        {
                            let _ = std::process::Command::new(exe)
                                .arg("--build-search-index")
                                .arg(db)
                                .stdin(std::process::Stdio::null())
                                .status();
                        }
                    });
                    let mut rank = None;
                    while !receive.is_closed() {
                        let job = pending.lock().unwrap().pop_front();
                        let Some(job) = job else {
                            if receive.recv_blocking().is_err() {
                                break;
                            }
                            continue;
                        };
                        let result = run(&mut reader, &mut rank, &job).unwrap_or_else(|e| {
                            let message = format!("{e:#}");
                            match job.query {
                                Query::Quick(_) => Event::Error(message),
                                Query::Page {
                                    generation, start, ..
                                } => Event::ReadFailed(
                                    crate::ReadKey::Library(generation, start),
                                    message,
                                ),
                            }
                        });
                        let Some(tx) = tx.upgrade() else { break };
                        let _ = tx.try_send(Request::Searched(job.revision, job.playlists, result));
                    }
                })?;
            self.queries = Some(send);
        }
        if let Some((query, playlists)) = query {
            self.queries.as_ref().unwrap().submit(Job {
                revision: self.revision,
                query,
                playlists,
            })?;
        }
        Ok(())
    }

    pub fn current(&self, revision: u64) -> bool {
        self.revision == revision
    }
}

#[test]
fn suggestions_do_not_evict_full_pages_when_the_reader_is_busy() -> anyhow::Result<()> {
    let (queue, receiver) = Queries::new();
    let page = |generation, start| Query::Page {
        generation,
        start,
        query: "polar".into(),
        kind: Some(Kind::Song),
    };
    for query in [
        page(1, 200),
        page(2, 0),
        Query::Quick("a".into()),
        page(2, 100),
        Query::Quick("ab".into()),
        page(2, 100),
    ] {
        queue.submit(Job {
            revision: 1,
            query,
            playlists: Arc::default(),
        })?;
    }
    assert_eq!(receiver.len(), 1);
    let jobs = queue.pending.lock().unwrap();
    assert_eq!(jobs.len(), 3);
    assert!(matches!(&jobs[0].query, Query::Quick(q) if q == "ab"));
    assert!(matches!(
        jobs[1].query,
        Query::Page {
            generation: 2,
            start: 0,
            ..
        }
    ));
    assert!(matches!(
        jobs[2].query,
        Query::Page {
            generation: 2,
            start: 100,
            ..
        }
    ));
    Ok(())
}

#[test]
fn display_changes_reuse_search_reader_but_retire_the_previous_query() -> anyhow::Result<()> {
    use muswag_library::{Record, Snapshot};
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let mut data = Snapshot {
        songs: vec![Record {
            id: "s".into(),
            title: "Winter".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    db.replace(&data)?;
    let (send, receive) = Queries::new();
    let pending = send.pending.clone();
    let mut worker = SearchWorker {
        revision: 1,
        generation: db.load("search_generation")?,
        queries: Some(send),
    };
    data.songs[0].cover = "new".into();
    db.replace(&data)?;
    worker.invalidate(&db);
    assert!(!worker.current(1));
    let (replies, _events) = async_channel::unbounded();
    for text in ["Win", "Winter"] {
        worker.request(
            &db,
            &replies,
            Some((Query::Quick(text.into()), Arc::default())),
        )?;
    }
    assert_eq!(receive.len(), 1);
    let mut pending = pending.lock().unwrap();
    assert_eq!(pending.len(), 1);
    let Some(Job {
        revision,
        query: Query::Quick(text),
        ..
    }) = pending.pop_front()
    else {
        panic!()
    };
    drop(pending);
    assert!(worker.current(revision));
    assert_eq!(text, "Winter");
    data.songs[0].title = "Spring".into();
    db.replace(&data)?;
    worker.invalidate(&db);
    assert!(receive.is_closed());
    assert!(!worker.current(revision));
    Ok(())
}
