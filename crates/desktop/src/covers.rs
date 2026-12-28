//! A disk hit must never wait for the network. A miss goes into a separate
//! priority queue. Repainting an item promotes its existing job in place.
mod disk;
use crate::{Art, Event};
use async_channel::Sender;
use disk::Disk;
pub(crate) use disk::LIFETIME;
use image::{ImageReader, RgbaImage};
use muswag_library::Client;
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub type Priority = Arc<AtomicU64>;

// Decoded RGBA pixels, independent of the on-disk PNG cache.
pub(crate) const MEMORY_TARGET: usize = 24 * 1024 * 1024;

pub struct Cached<I> {
    pub image: I,
    // Requested size, even if the source itself was smaller.
    pub side: u32,
    pub bytes: usize,
    pub expires: Instant,
    pub last_seen: std::cell::Cell<u64>,
}
pub enum Command {
    Load(Job),
    Clear(u64),
}
pub struct Job {
    pub client: Client,
    pub art: Art,
    pub priority: Priority,
}
impl Job {
    fn key(&self) -> String {
        let user = self.client.credentials();
        let key = md5::compute(format!("{}\0{}\0{}", user.url, user.username, self.art.id));
        format!("{key:x}")
    }
    fn cached(&self, disk: &Disk) -> Option<(RgbaImage, Duration)> {
        let key = self.key();
        if self.art.side == Art::THUMBNAIL
            && let Some(small) = disk.read(&key, Art::THUMBNAIL)
        {
            return Some(small);
        }
        let (full, remaining) = disk.read(&key, Art::FULL)?;
        Some((self.sized(disk, &key, full, remaining)?, remaining))
    }
    fn sized(
        &self,
        disk: &Disk,
        key: &str,
        full: RgbaImage,
        remaining: Duration,
    ) -> Option<RgbaImage> {
        let small = fit(full, self.art.side)?;
        if self.art.side == Art::THUMBNAIL {
            let _ = disk.save(key, self.art.session, Art::THUMBNAIL, &small, remaining);
        }
        Some(small)
    }
    fn fetch(&self, disk: &Disk) -> Option<RgbaImage> {
        let data = self.client.cover(&self.art.id, Art::FULL).ok()?;
        let full = fit(decode(Cursor::new(data))?, Art::FULL)?;
        let key = self.key();
        if disk
            .save(&key, self.art.session, Art::FULL, &full, LIFETIME)
            .is_err()
        {
            return fit(full, self.art.side);
        }
        self.sized(disk, &key, full, LIFETIME)
    }
}
fn decode(data: impl std::io::BufRead + std::io::Seek) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(data).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgba8())
}
fn fit(img: RgbaImage, side: u32) -> Option<RgbaImage> {
    let (w, h) = img.dimensions();
    if w.max(h) <= side {
        return Some(img);
    }
    let (nw, nh) = rune::image::scaled_dimensions(w, h, side);
    let pixels = rune::downsample_rgba(w, h, &img, nw, nh).ok()?;
    RgbaImage::from_raw(nw, nh, pixels)
}
fn newest(queue: &mut Vec<Job>) -> Option<Job> {
    let index = queue
        .iter()
        .enumerate()
        .max_by_key(|(i, j)| (j.priority.load(Ordering::Relaxed), std::cmp::Reverse(*i)))?
        .0;
    Some(queue.remove(index))
}
pub fn start(dir: PathBuf, events: Sender<Event>) -> Sender<Command> {
    let (send, reads) = async_channel::unbounded();
    // Initial cleanup can walk thousands of files. Don't delay profile startup.
    thread::spawn(move || {
        let disk = Arc::new(Disk::open(dir, disk::LIMIT));
        run(reads, events, disk);
    });
    send
}

fn run(reads: async_channel::Receiver<Command>, events: Sender<Event>, disk: Arc<Disk>) {
    let pending = Arc::new(Mutex::new(Vec::<Job>::new()));
    // Bound the wake-ups, not the visible set. Each worker drains jobs until
    // the queue is empty, so a large viewport never has to resubmit a miss.
    let (wake, jobs) = async_channel::bounded::<()>(6);
    for _ in 0..6 {
        let (jobs, pending, events, disk) =
            (jobs.clone(), pending.clone(), events.clone(), disk.clone());
        thread::spawn(move || {
            while jobs.recv_blocking().is_ok() {
                loop {
                    let Some(job) = newest(&mut pending.lock().unwrap()) else {
                        break;
                    };
                    if job.priority.load(Ordering::Relaxed) == 0 {
                        let _ = events.try_send(Event::Skipped(job.art));
                        continue;
                    }
                    let image = job.fetch(&disk);
                    if events.try_send(Event::Image(job.art, image)).is_err() {
                        return;
                    }
                }
            }
        });
    }
    // A full-size PNG decode or thumbnail repair must not stall the other
    // visible covers. The model coalesces requests for the same cover ID.
    for _ in 0..2 {
        let (reads, pending, wake, events, disk) = (
            reads.clone(),
            pending.clone(),
            wake.clone(),
            events.clone(),
            disk.clone(),
        );
        thread::spawn(move || {
            while let Ok(command) = reads.recv_blocking() {
                let job = match command {
                    Command::Load(job) => job,
                    Command::Clear(session) => {
                        let success = disk.clear(session);
                        let _ = events.try_send(Event::CoversCleared(session, success));
                        continue;
                    }
                };
                if job.priority.load(Ordering::Relaxed) == 0 {
                    let _ = events.try_send(Event::Skipped(job.art));
                    continue;
                }
                if let Some((img, remaining)) = job.cached(&disk) {
                    if events
                        .try_send(Event::CachedImage(job.art.clone(), img, remaining))
                        .is_err()
                    {
                        break;
                    }
                    // Display stale pixels immediately, then refresh in the
                    // same bounded network pool used for misses.
                    if !remaining.is_zero() {
                        continue;
                    }
                }
                let mut queue = pending.lock().unwrap();
                if queue.len() >= 64 {
                    queue.retain(|pending| {
                        if pending.priority.load(Ordering::Relaxed) == 0 {
                            let _ = events.try_send(Event::Skipped(pending.art.clone()));
                            false
                        } else {
                            true
                        }
                    });
                }
                queue.push(job);
                let _ = wake.try_send(());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muswag_library::Credentials;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        time::{Duration, Instant},
    };

    fn job(server: &TcpListener, id: &str) -> Job {
        let url = format!("http://{}", server.local_addr().unwrap());
        Job {
            client: Client::new(Credentials::new(&url, "test", "fixture").unwrap()).unwrap(),
            art: Art {
                session: 0,
                id: id.into(),
                side: Art::THUMBNAIL,
            },
            priority: Arc::new(AtomicU64::new(1)),
        }
    }

    fn respond(server: TcpListener) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            // The form body can arrive separately. Closing a socket with an
            // unread POST can reset the connection before the client reads the PNG.
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = BufReader::new(&socket);
            let mut length = None;
            for line in request.by_ref().lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if let Some((key, value)) = line.split_once(':')
                    && key.eq_ignore_ascii_case("content-length")
                {
                    length = Some(value.trim().parse::<usize>().unwrap());
                }
            }
            request.read_exact(&mut vec![0; length.unwrap()]).unwrap();
            let mut png = Cursor::new(Vec::new());
            RgbaImage::new(400, 200)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let bytes = png.into_inner();
            write!(socket,"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",bytes.len()).unwrap();
            socket.write_all(&bytes).unwrap();
        })
    }

    #[test]
    fn stale_thumbnail_is_served_before_refresh_and_replaced_with_its_source() {
        let dir = tempfile::tempdir().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let job = job(&server, "same-id");
        let key = job.key();
        let disk = Disk::open(dir.path().into(), disk::LIMIT);
        // Repairing a thumbnail must not reset the original download time.
        disk.save(&key, 0, 400, &RgbaImage::new(200, 400), Duration::ZERO)
            .unwrap();
        let (tx, rx) = async_channel::unbounded();
        let jobs = start(dir.path().into(), tx);
        jobs.try_send(Command::Load(job)).unwrap();
        let next = || {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Ok(e) = rx.try_recv() {
                    return e;
                }
                assert!(Instant::now() < deadline, "missing cover event");
                thread::sleep(Duration::from_millis(5));
            }
        };
        assert!(
            matches!(next(),Event::CachedImage(_,img,Duration::ZERO) if img.dimensions()==(48,96))
        );
        let responder = respond(server);
        assert!(matches!(next(),Event::Image(_,Some(img)) if img.dimensions()==(96,48)));
        responder.join().unwrap();
        for (side, size) in [(96, (96, 48)), (400, (400, 200))] {
            let (img, ttl) = disk.read(&key, side).unwrap();
            assert_eq!(img.dimensions(), size);
            assert!(ttl > Duration::from_secs(86400));
        }
    }

    #[test]
    fn one_download_serves_all_sizes_and_repairs_bad_thumbnails() {
        let dir = tempfile::tempdir().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut j = job(&server, "album");
        let disk = Disk::open(dir.path().into(), disk::LIMIT);
        let responder = respond(server);
        assert_eq!(j.fetch(&disk).unwrap().dimensions(), (96, 48));
        responder.join().unwrap();
        let thumb = disk.file(&j.key(), 96);
        fs::write(&thumb, b"truncated").unwrap();
        assert_eq!(j.cached(&disk).unwrap().0.dimensions(), (96, 48));
        assert_eq!(disk.read(&j.key(), 96).unwrap().0.dimensions(), (96, 48));
        j.art.side = 200;
        assert_eq!(j.cached(&disk).unwrap().0.dimensions(), (200, 100));
        assert!(!disk.file(&j.key(), 200).exists());
        j.art.side = Art::FULL;
        assert_eq!(j.cached(&disk).unwrap().0.dimensions(), (400, 200));
    }

    #[test]
    fn disk_hits_survive_six_stalled_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let (tx, rx) = async_channel::unbounded();
        let jobs = start(dir.path().into(), tx);
        let mut sockets = vec![];
        for i in 0..6 {
            jobs.try_send(Command::Load(job(&server, &i.to_string())))
                .unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while sockets.len() < 6 {
            if let Ok((socket, _)) = server.accept() {
                sockets.push(socket)
            }
            assert!(Instant::now() < deadline, "downloads never started");
            thread::sleep(Duration::from_millis(5));
        }
        // Fill more than the old pending limit. All requests are still visible.
        for i in 6..110 {
            jobs.try_send(Command::Load(job(&server, &i.to_string())))
                .unwrap();
        }
        let hit = job(&server, "local");
        RgbaImage::new(96, 96)
            .save(dir.path().join(format!("{}-96.png", hit.key())))
            .unwrap();
        jobs.try_send(Command::Load(hit)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(event) = rx.try_recv() {
                assert!(
                    matches!(event,Event::CachedImage(art,_,_) if art.id=="local"),
                    "visible request was evicted"
                );
                break;
            }
            assert!(Instant::now() < deadline, "cache blocked on network");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn cancelled_jobs_do_not_contact_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let (tx, rx) = async_channel::unbounded();
        let jobs = start(dir.path().into(), tx);
        let old = job(&server, "old");
        old.priority.store(0, Ordering::Relaxed);
        jobs.try_send(Command::Load(old)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while rx.try_recv().is_err() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(server.accept().is_err());
    }
    #[test]
    fn visible_jobs_overtake_old_requests_in_render_order() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut queue = vec![
            job(&server, "old"),
            job(&server, "top"),
            job(&server, "bottom"),
        ];
        for j in &queue[1..] {
            j.priority.store(10, Ordering::Relaxed)
        }
        assert_eq!(newest(&mut queue).unwrap().art.id, "top");
        queue[0].priority.store(11, Ordering::Relaxed);
        assert_eq!(newest(&mut queue).unwrap().art.id, "old");
    }
}
