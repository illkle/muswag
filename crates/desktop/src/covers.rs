//! A disk hit must never wait for the network. A miss goes into a separate
//! priority queue. Repainting an item promotes its existing job in place.
use crate::{Art, Event};
use async_channel::Sender;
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
};

pub type Priority = Arc<AtomicU64>;

pub struct Cached<I> {
    pub image: I,
    pub last_seen: std::cell::Cell<u64>,
}
pub struct Job {
    pub client: Client,
    pub art: Art,
    pub priority: Priority,
}
impl Job {
    fn file(&self, dir: &Path, side: u32) -> PathBuf {
        let user = self.client.credentials();
        let key = md5::compute(format!("{}\0{}\0{}", user.url, user.username, self.art.id));
        dir.join(format!("{key:x}-{side}.png"))
    }
    fn cached(&self, dir: &Path) -> Option<RgbaImage> {
        if !self.art.large
            && let Some(small) = read(&self.file(dir, 96))
        {
            return Some(small);
        }
        let full = read(&self.file(dir, 400))?;
        Some(self.sized(dir, full))
    }
    fn sized(&self, dir: &Path, full: RgbaImage) -> RgbaImage {
        if self.art.large {
            return full;
        }
        let small = fit(full, 96);
        save(&small, &self.file(dir, 96));
        small
    }
    fn fetch(&self, dir: &Path) -> Option<RgbaImage> {
        let data = self.client.cover(&self.art.id, 400).ok()?;
        let full = fit(decode(&data)?, 400);
        let _ = fs::create_dir_all(dir);
        save(&full, &self.file(dir, 400));
        Some(self.sized(dir, full))
    }
}
fn read(file: &Path) -> Option<RgbaImage> {
    let bytes = fs::read(file).ok()?;
    decode(&bytes)
}
fn decode(data: &[u8]) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgba8())
}
fn fit(img: RgbaImage, side: u32) -> RgbaImage {
    let edge = img.width().max(img.height());
    if edge <= side {
        return img;
    }
    image::imageops::thumbnail(
        &img,
        (img.width() * side / edge).max(1),
        (img.height() * side / edge).max(1),
    )
}
fn save(img: &RgbaImage, file: &Path) {
    let tmp = file.with_extension("tmp");
    if img.save_with_format(&tmp, image::ImageFormat::Png).is_ok() {
        let _ = fs::rename(tmp, file);
    }
}
// GPUI expects BGRA. Do the conversion on the thread that decoded the
// cover, after any disk writes, so a hot cache doesn't stall the window.
fn bgra(mut image: RgbaImage) -> RgbaImage {
    for p in image.pixels_mut() {
        p.0.swap(0, 2);
    }
    image
}
fn newest(queue: &mut Vec<Job>) -> Option<Job> {
    let index = queue
        .iter()
        .enumerate()
        .max_by_key(|(i, j)| (j.priority.load(Ordering::Relaxed), std::cmp::Reverse(*i)))?
        .0;
    Some(queue.remove(index))
}
pub fn start(dir: PathBuf, events: Sender<Event>) -> Sender<Job> {
    let (disk, reads) = async_channel::unbounded::<Job>();
    let pending = Arc::new(Mutex::new(Vec::<Job>::new()));
    // Bound the wake-ups, not the visible set. Each worker drains jobs until
    // the queue is empty, so a large viewport never has to resubmit a miss.
    let (wake, jobs) = async_channel::bounded::<()>(6);
    for _ in 0..6 {
        let (jobs, pending, events, dir) =
            (jobs.clone(), pending.clone(), events.clone(), dir.clone());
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
                    let image = job.fetch(&dir).map(bgra);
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
        let (reads, pending, wake, events, dir) = (
            reads.clone(),
            pending.clone(),
            wake.clone(),
            events.clone(),
            dir.clone(),
        );
        thread::spawn(move || {
            while let Ok(job) = reads.recv_blocking() {
                if job.priority.load(Ordering::Relaxed) == 0 {
                    let _ = events.try_send(Event::Skipped(job.art));
                    continue;
                }
                if let Some(img) = job.cached(&dir) {
                    if events
                        .try_send(Event::Image(job.art, Some(bgra(img))))
                        .is_err()
                    {
                        break;
                    }
                    continue;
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
    disk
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
                large: false,
            },
            priority: Arc::new(AtomicU64::new(1)),
        }
    }

    #[test]
    fn one_download_serves_both_sizes_and_repairs_bad_thumbnails() {
        let dir = tempfile::tempdir().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut j = job(&server, "album");
        let responder = thread::spawn(move || {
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
        });
        assert_eq!(j.fetch(dir.path()).unwrap().dimensions(), (96, 48));
        responder.join().unwrap();
        let thumb = j.file(dir.path(), 96);
        fs::write(&thumb, b"truncated").unwrap();
        assert_eq!(j.cached(dir.path()).unwrap().dimensions(), (96, 48));
        assert_eq!(read(&thumb).unwrap().dimensions(), (96, 48));
        j.art.large = true;
        assert_eq!(j.cached(dir.path()).unwrap().dimensions(), (400, 200));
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
            jobs.try_send(job(&server, &i.to_string())).unwrap();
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
            jobs.try_send(job(&server, &i.to_string())).unwrap();
        }
        let hit = job(&server, "local");
        save(&RgbaImage::new(96, 96), &hit.file(dir.path(), 96));
        jobs.try_send(hit).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(event) = rx.try_recv() {
                assert!(
                    matches!(event,Event::Image(art,Some(_)) if art.id=="local"),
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
        jobs.try_send(old).unwrap();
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
