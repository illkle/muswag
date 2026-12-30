//! The player reads a short-lived loopback URL. A shared download belongs
//! to the queue window, independently of mpv's probes, seeks and sockets.
//! Only opaque keys and complete files survive a session.
mod download;
mod http;
mod store;
#[cfg(test)]
mod tests;

use crate::Client;
use anyhow::Result;
use download::State;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, AtomicI64, Ordering::Relaxed},
    },
    thread,
    time::Duration,
};
pub use store::PendingRemoval;
use store::Store;
use tiny_http::{Method, Response, Server};

type Registry = Arc<Mutex<HashMap<String, Weak<Lease>>>>;

pub struct AudioCache {
    manager: Arc<Manager>,
    routes: Registry,
    server: Arc<Server>,
}

struct Manager {
    store: Option<Mutex<Store>>,
    http: ureq::Agent,
    window: Mutex<Vec<Weak<Track>>>,
    reschedule: Condvar,
}

struct Track {
    manager: Arc<Manager>,
    token: u128,
    upstream: String,
    key: String,
    id: String,
    stored: AtomicBool,
    state: Mutex<State>,
    changed: Condvar,
    current: AtomicBool,
    played: AtomicI64,
    complete: AtomicBool,
    ahead: AtomicBool,
    progress: DownloadProgress,
}

/// No file handles, credentials or database locks on the Rune thread.
#[derive(Clone, Default)]
pub struct DownloadProgress(Arc<Mutex<Progress>>);

#[derive(Default)]
struct Progress {
    ranges: Vec<(f32, f32)>,
    finished: bool,
}

impl DownloadProgress {
    pub fn fraction(&self) -> Option<f32> {
        let p = self.0.lock().unwrap();
        (!p.ranges.is_empty()).then(|| p.ranges.iter().map(|(a, b)| b - a).sum::<f32>().min(1.))
    }

    /// Byte intervals expressed as fractions of the original file. These
    /// approximate time for variable bitrate recordings.
    pub fn ranges(&self) -> Vec<(f32, f32)> {
        self.0.lock().unwrap().ranges.clone()
    }

    pub fn finished(&self) -> bool {
        self.0.lock().unwrap().finished
    }
}

// Download threads and outstanding HTTP responses hold a Track, never a
// Lease. Dropping the last queue reference immediately revokes the route
// and releases the reservation even during a blocked upstream read.
struct Lease(Arc<Track>);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.cancel(false);
    }
}

pub struct Source {
    lease: Arc<Lease>,
    pub url: String,
    listened: AtomicBool,
}

impl Source {
    fn track(&self) -> &Arc<Track> {
        &self.lease.0
    }

    pub fn progress(&self) -> DownloadProgress {
        self.track().progress.clone()
    }

    pub fn listen(&self) {
        if self.listened.load(Relaxed) {
            return;
        }
        let t = self.track();
        let Some(mut store) = t.manager.store() else {
            return;
        };
        if let Ok(seq) = store.listen(&t.key) {
            t.played.store(seq, Relaxed);
            self.listened.store(true, Relaxed);
        }
    }

    /// Give the next recording a head start once the current one has a
    /// comfortable lead. Never start the second successor on a thin buffer.
    pub fn playhead(&self, seconds: f64, duration: f64) {
        let t = self.track();
        if t.complete.load(Relaxed) || duration <= 0. {
            return;
        }
        let pos = (seconds / duration) as f32;
        // Hysteresis keeps a variable connection from rapidly toggling
        // the next transfer at the boundary.
        let threshold = if t.ahead.load(Relaxed) { 8. } else { 20. };
        let ahead = t
            .progress
            .0
            .lock()
            .unwrap()
            .ranges
            .iter()
            .any(|&(a, b)| a <= pos && (b == 1. || f64::from(b - pos) * duration >= threshold));
        if t.ahead.swap(ahead, Relaxed) != ahead && ahead {
            t.manager.advance();
        }
    }

    /// mpv accepted a seek, or finished switching to its new position.
    pub fn seeking(&self, pending: bool) {
        let t = self.track();
        if !t.complete.load(Relaxed)
            && let State::Local(local) = &mut *t.state.lock().unwrap()
        {
            local.seeking(pending);
            t.changed.notify_all();
        }
    }

    pub fn stalled(&self) {
        self.track().ahead.store(false, Relaxed);
    }

    /// mpv may report EOF after draining the last few seconds of a broken
    /// HTTP response. Distinguish that from reaching the end of the track.
    pub fn interrupted(&self) -> bool {
        matches!(
            *self.track().state.lock().unwrap(),
            State::Failed { opened: true }
        )
    }

    pub fn invalidate(&self) {
        self.track().cancel(true);
    }
}

impl Manager {
    fn store(&self) -> Option<std::sync::MutexGuard<'_, Store>> {
        self.store.as_ref().map(|store| store.lock().unwrap())
    }

    // Suspend speculative reads at chunk boundaries if the current track
    // starts to starve or the queue changes. Never hold a transfer lock
    // during this wait. A promotion or cancellation wakes all waiters.
    fn wait_for_turn(&self, track: &Track) {
        if track.current.load(Relaxed) {
            return;
        }
        let mut window = self.window.lock().unwrap();
        while let Some(index) = window.iter().position(|t| std::ptr::eq(t.as_ptr(), track))
            && index > 0
        {
            // Reordering can demote an active transfer to second place.
            // Only the immediate successor may run on a partial lead.
            let ready = window[..index].iter().all(|t| {
                t.upgrade()
                    .is_none_or(|t| t.progress.finished() || (index == 1 && t.ahead.load(Relaxed)))
            });
            if ready {
                break;
            }
            window = self.reschedule.wait(window).unwrap();
        }
    }

    fn remove(&self, track: &Track) {
        let mut window = self.window.lock().unwrap();
        if window
            .first()
            .is_some_and(|t| std::ptr::eq(t.as_ptr(), track))
        {
            window.clear();
        } else {
            window.retain(|t| !std::ptr::eq(t.as_ptr(), track));
        }
        self.reschedule.notify_all();
    }

    fn advance(&self) {
        let next = {
            let window = self.window.lock().unwrap();
            self.reschedule.notify_all();
            let Some(current) = window.first().and_then(Weak::upgrade) else {
                return;
            };
            let full = current.complete.load(Relaxed);
            if !full && !current.ahead.load(Relaxed) {
                return;
            }
            window
                .iter()
                .skip(1)
                .take(if full { 2 } else { 1 })
                .filter_map(Weak::upgrade)
                // A failed or oversized first successor must not leave the
                // second one waiting forever. Promotion retries a deferred open.
                .find(|t| !t.progress.finished())
        };
        if let Some(t) = next {
            t.start(false);
        }
    }
}

fn key(client: &Client, id: &str) -> String {
    let account = client.credentials();
    format!(
        "{:x}",
        md5::compute(format!("{}\0{}\0{id}", account.url, account.username))
    )
}

impl AudioCache {
    pub fn open(root: &Path) -> Result<Self> {
        Self::listen(Some(Mutex::new(Store::open(root)?)))
    }

    /// Even if the local index is unavailable, keep signed server URLs
    /// inside the library and expose only a loopback capability to mpv.
    pub fn streaming() -> Result<Self> {
        Self::listen(None)
    }

    fn listen(store: Option<Mutex<Store>>) -> Result<Self> {
        let routes = Registry::default();
        let server = Arc::new(Server::http("127.0.0.1:0").map_err(anyhow::Error::from_boxed)?);
        let listener = server.clone();
        let registry = routes.clone();
        thread::Builder::new()
            .name("audio-cache".into())
            .spawn(move || {
                while let Ok(req) = listener.recv() {
                    let lease = registry
                        .lock()
                        .unwrap()
                        .get(req.url())
                        .and_then(Weak::upgrade);
                    if let Some(lease) = lease
                        && matches!(req.method(), Method::Get | Method::Head)
                    {
                        let t = lease.0.clone();
                        let _ =
                            thread::Builder::new()
                                .name("audio-response".into())
                                .spawn(move || {
                                    let _ = t.serve(req);
                                });
                    } else {
                        let _ = req.respond(Response::empty(404));
                    }
                }
            })?;
        let http = ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_per_read(Some(Duration::from_secs(120)))
            .build()
            .into();
        Ok(Self {
            manager: Arc::new(Manager {
                store,
                http,
                window: Mutex::default(),
                reschedule: Condvar::new(),
            }),
            routes,
            server,
        })
    }

    pub fn resize(&self, bytes: u64) -> Result<()> {
        self.manager
            .store()
            .map_or(Ok(()), |mut store| store.resize(bytes))
    }

    /// Sign-out also removes recordings excluded from the automatic budget.
    pub fn clear(&self) -> Result<()> {
        self.revoke();
        self.manager
            .store()
            .map_or(Ok(()), |mut store| store.clear())
    }

    /// Called only when the on-disk store could not be opened and no
    /// downloads can be writing to the profile.
    pub fn clear_unavailable(root: &Path) -> Result<()> {
        Store::clear_unavailable(root)
    }

    fn revoke(&self) {
        for (_, lease) in self.routes.lock().unwrap().drain() {
            if let Some(lease) = lease.upgrade() {
                lease.0.cancel(false);
            }
        }
    }

    /// Move an existing complete recording in or out of user-managed storage.
    pub fn set_pinned(&self, client: &Client, id: &str, pinned: bool) -> Result<bool> {
        self.manager.store().map_or(Ok(false), |store| {
            store.set_pinned(&key(client, id), pinned)
        })
    }

    pub fn source(&self, client: &Client, id: &str, current: bool) -> Result<Source> {
        let key = key(client, id);
        let mut routes = self.routes.lock().unwrap();
        routes.retain(|_, t| t.strong_count() > 0);
        let existing = routes.values().filter_map(Weak::upgrade).find(|lease| {
            lease.0.key == key
                && !matches!(
                    *lease.0.state.lock().unwrap(),
                    State::Cancelled | State::Failed { .. }
                )
        });
        let lease = match existing {
            Some(lease) => lease,
            None => Arc::new(Lease(Arc::new(Track {
                manager: self.manager.clone(),
                token: rand::random(),
                upstream: client.stream(id)?,
                key,
                id: id.to_owned(),
                stored: AtomicBool::new(false),
                state: Mutex::new(State::Idle),
                changed: Condvar::new(),
                current: AtomicBool::new(current),
                played: AtomicI64::new(0),
                complete: AtomicBool::new(false),
                ahead: AtomicBool::new(false),
                progress: DownloadProgress::default(),
            }))),
        };
        let path = format!("/{:032x}", lease.0.token);
        let url = format!("http://{}{path}", self.server.server_addr());
        routes.insert(path, Arc::downgrade(&lease));
        drop(routes);
        if current {
            lease.0.current.store(true, Relaxed);
            lease.0.start(true);
        }
        Ok(Source {
            lease,
            url,
            listened: AtomicBool::new(false),
        })
    }

    /// Keep a single occurrence in mpv's playlist, but prepare up to two
    /// distinct successors independently of when mpv opens the next URL.
    pub fn preload(&self, current: &Source, upcoming: &[Source]) {
        let mut window = vec![Arc::downgrade(current.track())];
        let mut keys = vec![current.track().key.clone()];
        current.track().current.store(true, Relaxed);
        current.track().start(true);
        for source in upcoming.iter().take(2) {
            let t = source.track();
            if !keys.contains(&t.key) {
                t.current.store(false, Relaxed);
                keys.push(t.key.clone());
                window.push(Arc::downgrade(t));
            }
        }
        *self.manager.window.lock().unwrap() = window;
        if let Some(mut store) = self.manager.store() {
            store.protected = keys;
        }
        self.manager.advance();
    }
}

impl Drop for AudioCache {
    fn drop(&mut self) {
        self.revoke();
        self.server.unblock();
    }
}
