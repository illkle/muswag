//! One loopback hop between Muswag and the disposable fixture. Never record
//! requests (even URLs carry credentials). The verifier talks directly to it.
use anyhow::{Result, ensure};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    thread,
    time::Duration,
};

#[derive(Default)]
pub struct Faults {
    pub offline: AtomicBool,
    pub fail_stream: AtomicBool,
    pub lose_create: AtomicBool,
    pub lose_update: AtomicBool,
    pub lose_scrobble: AtomicBool,
    pub gateway_before: AtomicBool,
    pub gateway_after: AtomicBool,
    pub creates: AtomicUsize,
    pub updates: AtomicUsize,
    pub scrobbles: AtomicUsize,
    pub rejected: AtomicUsize,
    pub covers: AtomicUsize,
    pub catalog_reads: AtomicUsize,
    pub album_lists: AtomicUsize,
    pub favorite_reads: AtomicUsize,
    pub album_reads: AtomicUsize,
    pub artist_reads: AtomicUsize,
}

pub struct Network {
    pub faults: Arc<Faults>,
    address: SocketAddr,
}

impl Network {
    pub fn new(url: &str) -> Result<Self> {
        let upstream: SocketAddr = url.trim_start_matches("http://").parse()?;
        ensure!(upstream.ip().is_loopback());
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let faults = Arc::new(Faults::default());
        let weak = Arc::downgrade(&faults);
        thread::spawn(move || {
            for socket in listener.incoming() {
                let Ok(socket) = socket else { break };
                let Some(state) = Weak::upgrade(&weak) else {
                    break;
                };
                thread::spawn(move || {
                    // mpv can cancel a prefetch by closing the socket.
                    let _ = relay(socket, upstream, &state);
                });
            }
        });
        Ok(Self { address, faults })
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }
}

// ureq sends form POSTs with a content length, mpv sends GETs with optional
// ranges. Close each response so a connection can't bypass a later outage.
fn relay(mut socket: TcpStream, upstream: SocketAddr, state: &Faults) -> io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut input = BufReader::new(&socket).take(64 * 1024);
    let mut request = String::new();
    input.read_line(&mut request)?;
    let path = request.split_whitespace().nth(1).unwrap_or_default();
    let stream = path.starts_with("/rest/stream.");
    // Count methods only. Never retain signed URLs, bodies or credentials.
    let method = path.split('.').next();
    let listen = method == Some("/rest/scrobble");
    let lose = match method {
        Some("/rest/createPlaylist") => Some(&state.lose_create),
        Some("/rest/updatePlaylist") => Some(&state.lose_update),
        Some("/rest/scrobble") => Some(&state.lose_scrobble),
        _ => None,
    };
    let counter = match method {
        Some("/rest/createPlaylist") => Some(&state.creates),
        Some("/rest/updatePlaylist") => Some(&state.updates),
        Some("/rest/scrobble") => Some(&state.scrobbles),
        Some("/rest/getCoverArt") => Some(&state.covers),
        Some("/rest/getArtists") => Some(&state.catalog_reads),
        Some("/rest/getAlbumList2") => Some(&state.album_lists),
        Some("/rest/getStarred2") => Some(&state.favorite_reads),
        Some("/rest/getAlbum") => Some(&state.album_reads),
        Some("/rest/getArtist") => Some(&state.artist_reads),
        _ => None,
    };
    if let Some(counter) = counter {
        counter.fetch_add(1, SeqCst);
    }
    let mut size = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("connection") {
                continue;
            }
            if name.eq_ignore_ascii_case("content-length") {
                size = value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                if size > 65536 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
        }
        request.push_str(&line);
    }
    let mut body = vec![0; size];
    input.read_exact(&mut body)?;
    if state.offline.load(SeqCst) || (stream && state.fail_stream.swap(false, SeqCst)) {
        state.rejected.fetch_add(1, SeqCst);
        return socket.write_all(
            b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        );
    }
    const BAD_GATEWAY: &[u8] =
        b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
    if listen && state.gateway_before.swap(false, SeqCst) {
        return socket.write_all(BAD_GATEWAY);
    }
    let mut server = TcpStream::connect(upstream)?;
    server.set_read_timeout(Some(Duration::from_secs(15)))?;
    write!(server, "{request}Connection: close\r\n\r\n")?;
    server.write_all(&body)?;
    // Let the upstream finish the mutation, then close the client connection
    // without sending a status line. The flag doubles as a completion signal.
    if listen && state.gateway_after.swap(false, SeqCst) {
        io::copy(&mut server, &mut io::sink())?;
        socket.write_all(BAD_GATEWAY)?;
    } else if let Some(flag) = lose.filter(|flag| flag.load(SeqCst)) {
        io::copy(&mut server, &mut io::sink())?;
        flag.store(false, SeqCst);
    } else {
        io::copy(&mut server, &mut socket)?;
    }
    Ok(())
}
