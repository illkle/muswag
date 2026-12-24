//! HTTP views of the completed and growing files. No upstream URL is exposed.
use super::{
    Track,
    download::{Response as Upstream, State, interval, validator, verified_range},
};
use anyhow::{Result, ensure};
use std::{
    io::{self, Read},
    ops::Range,
    sync::Arc,
};
use tiny_http::{Header, Request, Response, StatusCode};

pub(super) fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).unwrap()
}

// mpv/FFmpeg uses single byte ranges for probing and seeking.
fn range(value: &str, len: u64) -> Option<(u64, u64)> {
    let (a, b) = value.strip_prefix("bytes=")?.split_once('-')?;
    let (start, end) = if a.is_empty() {
        (len.saturating_sub(b.parse().ok()?), len)
    } else {
        (
            a.parse().ok()?,
            if b.is_empty() {
                len
            } else {
                b.parse::<u64>().ok()?.saturating_add(1).min(len)
            },
        )
    };
    (start < end).then_some((start, end))
}

fn serve_range<R: Read>(
    req: Request,
    requested: Option<&str>,
    len: u64,
    upstream: Option<Range<u64>>,
    mut headers: Vec<Header>,
    open: impl FnOnce(u64) -> io::Result<R>,
) -> io::Result<()> {
    headers.push(header("Accept-Ranges", "bytes"));
    let (start, mut end) = if let Some(value) = requested {
        let Some((a, b)) = range(value, len) else {
            req.respond(
                Response::empty(416)
                    .with_header(header("Content-Range", &format!("bytes */{len}"))),
            )?;
            return Ok(());
        };
        (a, b)
    } else {
        (0, len)
    };
    if let Some(span) = upstream {
        // Never relay the wrong bytes as a successful seek. A 206 may
        // cover fewer bytes than requested or extend beyond our range.
        if span.start != start || requested.is_none() && span.end != len {
            return req.respond(Response::empty(502));
        }
        end = end.min(span.end);
    }
    let status = if requested.is_some() {
        headers.push(header(
            "Content-Range",
            &format!("bytes {start}-{}/{len}", end - 1),
        ));
        206
    } else {
        200
    };
    let reader = open(start)?;
    let size = end - start;
    req.respond(
        Response::new(
            StatusCode(status),
            headers,
            reader.take(size),
            Some(size as usize),
            None,
        )
        .with_chunked_threshold(usize::MAX),
    )?;
    Ok(())
}

impl Track {
    pub(super) fn serve(self: Arc<Self>, req: Request) -> Result<()> {
        let requested = req
            .headers()
            .iter()
            .find(|h| h.field.equiv("Range"))
            .map(|h| h.value.as_str().to_owned());
        let mut state = loop {
            self.start(true);
            let mut state = self.state.lock().unwrap();
            while matches!(*state, State::Opening) {
                state = self.changed.wait(state).unwrap();
            }
            // We might have joined a speculative open just as it failed.
            if !matches!(*state, State::Deferred) {
                break state;
            }
        };
        let mut headers = Vec::new();
        let (length, tag) = match &mut *state {
            State::Local(local) => {
                if let Some(mime) = &local.mime {
                    headers.push(header("Content-Type", mime));
                }
                (local.length, local.validator.clone())
            }
            State::Stream(initial) => {
                let initial = initial.take();
                drop(state);
                return self.stream(req, requested.as_deref(), initial.map(|r| *r));
            }
            State::Cancelled => {
                drop(state);
                req.respond(Response::empty(404))?;
                return Ok(());
            }
            _ => {
                // Only an open failure is safe to retry on the same route.
                // Readers of a failed partial file belong to the old copy.
                if matches!(*state, State::Failed { opened: false }) {
                    *state = State::Idle;
                }
                drop(state);
                req.respond(Response::empty(502))?;
                return Ok(());
            }
        };
        drop(state);
        let open = |pos| Reader {
            track: self,
            length,
            tag,
            pos,
            first: true,
            stream: None,
        };
        if let Some(length) = length {
            serve_range(req, requested.as_deref(), length, None, headers, |pos| {
                Ok(open(pos))
            })?;
        } else {
            // With chunked transfer there is no trustworthy byte length
            // until EOF. Do not invent a seekable range.
            req.respond(Response::new(StatusCode(200), headers, open(0), None, None))?;
        }
        Ok(())
    }

    // Only used when disk caching is disabled, full or unavailable. Range
    // emulation still lets mpv open files with an index at the end.
    fn stream(
        &self,
        req: Request,
        requested: Option<&str>,
        initial: Option<Upstream>,
    ) -> Result<()> {
        let response = match initial {
            Some(response)
                if requested == Some("bytes=0-")
                    || response.status().as_u16() == 200
                    || requested.is_none()
                        && interval(&response).is_some_and(|(span, n)| span == (0..n)) =>
            {
                response
            }
            _ => self.get(requested, None)?,
        };
        let (upstream, length) = if response.status().as_u16() == 206 {
            let Some((span, total)) = interval(&response) else {
                req.respond(Response::empty(502))?;
                return Ok(());
            };
            (Some(span), Some(total))
        } else {
            (None, response.body().content_length())
        };
        let headers = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(|v| header("Content-Type", v))
            .into_iter()
            .collect();
        let mut reader = response.into_body().into_reader();
        if let Some(len) = length {
            let skip_prefix = upstream.is_none() && req.method() != &tiny_http::Method::Head;
            serve_range(req, requested, len, upstream, headers, |start| {
                if skip_prefix {
                    skip(&mut reader, start)?;
                }
                Ok(reader)
            })?;
        } else {
            req.respond(Response::new(StatusCode(200), headers, reader, None, None))?;
        }
        Ok(())
    }
}

fn skip(reader: &mut impl Read, count: u64) -> io::Result<()> {
    if count > 0 && io::copy(&mut reader.take(count), &mut io::sink())? != count {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

struct Reader {
    track: Arc<Track>,
    length: Option<u64>,
    tag: Option<String>,
    pos: u64,
    first: bool,
    stream: Option<ureq::BodyReader<'static>>,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.stream.is_none() {
            if let Some(n) = self.track.read(self.pos, self.first, buf)? {
                self.first = false;
                self.pos += n as u64;
                return Ok(n);
            }
            // A resize or failed write removed the reservation mid-play.
            self.stream = Some(self.resume().map_err(|_| io::ErrorKind::UnexpectedEof)?);
        }
        self.stream.as_mut().unwrap().read(buf)
    }
}

impl Reader {
    fn resume(&self) -> Result<ureq::BodyReader<'static>> {
        let tag = self.tag.as_deref();
        let response = self.track.get(Some(&format!("bytes={}-", self.pos)), tag)?;
        let full = response.status().as_u16() == 200;
        // A 200 after If-Range can mean the server replaced the file.
        // Never splice a different version into a partly served response.
        if full {
            ensure!(tag.is_none() || tag == validator(&response));
            let length = response.body().content_length();
            ensure!(self.length.zip(length).is_none_or(|(a, b)| a == b));
        } else {
            verified_range(&response, self.pos, self.length, tag)?;
        }
        let mut reader = response.into_body().into_reader();
        if full {
            skip(&mut reader, self.pos)?;
        }
        Ok(reader)
    }
}
