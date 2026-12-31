//! A bounded, local record of listen sync failures. Never persist an exception,
//! request, server-supplied error message, track ID or URL in this log.
use super::{Library, ListenRefused, not_sent};
use anyhow::Result;
use rusqlite::params;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiagnosticStats {
    pub total: i64,
    pub last_24h: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListenStatus {
    Queued,
    Retrying,
    Recovered,
    Local,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub recorded: Option<String>,
    pub started: String,
    pub track: Option<String>,
    pub reason: String,
    pub elapsed_ms: Option<i64>,
    pub status: ListenStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenFailureKind {
    NotSent,
    AccessDenied,
    Rejected,
    UnknownOutcome,
}

#[derive(Debug)]
pub struct ListenFailure {
    kind: ListenFailureKind,
    reason: String,
    recorded: i64,
    elapsed: Option<Duration>,
}

impl ListenFailure {
    fn new(kind: ListenFailureKind, reason: String, elapsed: Option<Duration>) -> Self {
        Self {
            kind,
            reason,
            elapsed,
            recorded: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64,
        }
    }

    /// Classify and timestamp the error on the network thread. Publication of
    /// a large catalog can delay the worker that commits this event to SQLite.
    pub fn request(error: &anyhow::Error, elapsed: Duration) -> Self {
        let kind = if not_sent(error) {
            ListenFailureKind::NotSent
        } else if let Some(refused) = error.downcast_ref::<ListenRefused>() {
            if refused.access_denied() {
                ListenFailureKind::AccessDenied
            } else {
                ListenFailureKind::Rejected
            }
        } else {
            // Even a 502 can arrive after the upstream applied the POST.
            ListenFailureKind::UnknownOutcome
        };
        Self::new(kind, Self::reason(error), Some(elapsed))
    }

    pub fn worker_unavailable() -> Self {
        Self::new(
            ListenFailureKind::NotSent,
            "Could not start the sync worker".into(),
            None,
        )
    }

    pub fn shutdown() -> Self {
        Self::new(
            ListenFailureKind::UnknownOutcome,
            "App closed while waiting for a reply".into(),
            None,
        )
    }

    fn reason(error: &anyhow::Error) -> String {
        use ureq::Error as Http;
        if let Some(refused) = error.downcast_ref::<ListenRefused>() {
            return refused.to_string();
        }
        // Only format allowlisted types. Even a low-level I/O error can
        // contain a URL, a proxy address or arbitrary text from a server.
        match error.downcast_ref::<Http>() {
            Some(Http::StatusCode(code)) => {
                let name = ureq::http::StatusCode::from_u16(*code)
                    .ok()
                    .and_then(|code| code.canonical_reason())
                    .unwrap_or("Server error");
                format!("HTTP {code} · {name}")
            }
            Some(Http::Timeout(phase)) => format!("Request timed out · {phase}"),
            Some(Http::HostNotFound) => "DNS lookup failed".into(),
            Some(Http::ConnectionFailed) => "Could not connect to the server".into(),
            Some(Http::ConnectProxyFailed(_)) => "Could not connect to the proxy".into(),
            Some(Http::Io(e)) => network_reason(e.kind()),
            Some(Http::Tls(_) | Http::Rustls(_)) => "TLS connection failed".into(),
            Some(Http::Json(e)) if e.is_io() => e
                .io_error_kind()
                .map(network_reason)
                .unwrap_or_else(|| "Could not read the response".into()),
            Some(Http::Json(e)) if e.is_eof() => "Incomplete JSON response".into(),
            Some(Http::Json(_)) => "Invalid JSON response".into(),
            Some(Http::Protocol(_)) => "Invalid HTTP response".into(),
            Some(Http::BodyExceedsLimit(_) | Http::LargeResponseHeader(..)) => {
                "Response too large".into()
            }
            Some(_) => "HTTP request failed".into(),
            None => "Invalid or missing Subsonic response".into(),
        }
    }
}

fn network_reason(kind: std::io::ErrorKind) -> String {
    use std::io::ErrorKind::*;
    match kind {
        UnexpectedEof => "Connection closed before the reply was complete".into(),
        ConnectionReset => "Connection reset while syncing the listen".into(),
        TimedOut => "Network request timed out".into(),
        _ => format!("Network I/O · {kind}"),
    }
}

pub(crate) fn trim_log(db: &rusqlite::Connection) -> Result<()> {
    // Keep second-level precision for the rolling window, then fold expired
    // counts into one number. No track metadata is needed for either count.
    let cutoff: i64 = db.query_row("SELECT unixepoch()-86400", [], |r| r.get(0))?;
    db.execute(
        "INSERT INTO listen_error_counts
         SELECT 0,sum(errors) FROM listen_error_counts
         WHERE occurred_at>0 AND occurred_at<=? HAVING count(*)>0
         ON CONFLICT(occurred_at) DO UPDATE SET errors=errors+excluded.errors",
        [cutoff],
    )?;
    db.execute(
        "DELETE FROM listen_error_counts WHERE occurred_at>0 AND occurred_at<=?",
        [cutoff],
    )?;
    db.execute(
        "DELETE FROM listen_diagnostics WHERE id <=
         (SELECT id FROM listen_diagnostics ORDER BY id DESC LIMIT 1 OFFSET 100)",
        [],
    )?;
    Ok(())
}

impl Library {
    pub fn fail_listen(&mut self, seq: i64, failure: ListenFailure) -> Result<ListenFailureKind> {
        use ListenFailureKind::*;
        let tx = self.db.transaction()?;
        let delivery = match failure.kind {
            NotSent | AccessDenied => "pending",
            Rejected | UnknownOutcome => "local",
        };
        if tx.execute(
            "UPDATE listens SET delivery=? WHERE seq=? AND delivery='uncertain'",
            params![delivery, seq],
        )? != 0
        {
            tx.execute(
                "INSERT INTO listen_diagnostics(listen,occurred_at,elapsed_ms,reason)
                 VALUES (?,?,?,?)",
                params![
                    seq,
                    failure.recorded,
                    failure.elapsed.map(|d| d.as_millis() as i64),
                    failure.reason
                ],
            )?;
            trim_log(&tx)?;
        }
        tx.commit()?;
        Ok(failure.kind)
    }

    /// Only run when acquiring the session, never on a secondary connection.
    /// A crash may have left a claimed listen without a recorded outcome.
    pub fn recover_listens(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO listen_diagnostics(listen,occurred_at,reason)
             SELECT seq,unixepoch(),'Previous session ended before saving a reply'
             FROM listens WHERE delivery='uncertain' ORDER BY seq",
            [],
        )?;
        if tx.changes() != 0 {
            tx.execute(
                "UPDATE listens SET delivery='local' WHERE delivery='uncertain'",
                [],
            )?;
            trim_log(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn diagnostic_stats(&self) -> Result<DiagnosticStats> {
        Ok(self.db.query_row(
            "SELECT coalesce(sum(errors),0),
                    coalesce(sum(errors) FILTER (WHERE occurred_at>unixepoch()-86400
                        AND occurred_at<=unixepoch()),0)
             FROM listen_error_counts",
            [],
            |r| {
                Ok(DiagnosticStats {
                    total: r.get(0)?,
                    last_24h: r.get(1)?,
                })
            },
        )?)
    }

    pub fn diagnostics(&self) -> Result<Vec<Diagnostic>> {
        let mut query = self.db.prepare(
            "SELECT datetime(d.occurred_at,'unixepoch','localtime'),
                    datetime(l.started/1000,'unixepoch','localtime'),
                    coalesce(json_extract(s.data,'$.title'),json_extract(f.data,'$.title')),
                    d.reason,d.elapsed_ms,l.delivery
             FROM listen_diagnostics d JOIN listens l ON l.seq=d.listen
             LEFT JOIN songs s ON s.id=l.song
             LEFT JOIN favorite_info f ON f.kind='song' AND f.id=l.song
             ORDER BY d.id DESC LIMIT 100",
        )?;
        let entries = query.query_map([], |r| {
            Ok(Diagnostic {
                recorded: r.get(0)?,
                started: r.get(1)?,
                track: r.get(2)?,
                reason: r.get(3)?,
                elapsed_ms: r.get(4)?,
                status: match r.get_ref(5)?.as_str()? {
                    "pending" => ListenStatus::Queued,
                    "uncertain" => ListenStatus::Retrying,
                    "confirmed" => ListenStatus::Recovered,
                    _ => ListenStatus::Local,
                },
            })
        })?;
        Ok(entries.collect::<rusqlite::Result<_>>()?)
    }

    pub fn clear_diagnostics(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM listen_diagnostics", [])?;
        tx.execute("DELETE FROM listen_error_counts", [])?;
        tx.commit()?;
        Ok(())
    }
}
