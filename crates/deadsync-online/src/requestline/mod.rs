//! Requestline: viewers request songs from the streamer's library on the web.
//! The caller owns the background worker lifetime.
//!
//! The worker speaks protocol 1:
//!
//! 1. `POST /v1/requestline/ticket` on ArrowCloud with the streamer's API key
//!    gives a single-use ticket and the websocket URL.
//! 2. One websocket stays open while the worker runs. The page uses it to show
//!    the game as connected, and closes requests when the game leaves.
//! 3. After `hello`, the library is uploaded (gzipped, through a presigned
//!    PUT) only when its hash differs from the server's.
//! 4. Each song start is reported so its first request leaves the queue, and
//!    each end (pass, fail or quit, not a restart) so the page shows it as
//!    last played rather than playing now.
mod connection;
mod library;
mod library_wire;
mod protocol_wire;

use crate::network;
use crate::smo_search::percent_encode;
use connection::{Env, LocalLibrary, Target, TargetError, Timing, Uploader};
use deadlib_log::warn;
use deadlib_net::{AgentConfig, HttpAgent};
use protocol_wire::{Ticket, decode_ticket};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

/// Environment variable that, when set, replaces the ArrowCloud API base for
/// the ticket call (for example `http://127.0.0.1:8787`). Intended for local
/// testing; never set this in production.
pub const ENV_BASE_URL_OVERRIDE: &str = "DEADSYNC_REQUESTLINE_URL";

/// A presigned PUT of the largest accepted library finishes well within this.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// The shared agents give up after seconds; an upload gets `UPLOAD_TIMEOUT`.
static UPLOAD_AGENT: LazyLock<HttpAgent> = LazyLock::new(|| {
    network::build_agent(AgentConfig {
        timeout: UPLOAD_TIMEOUT,
    })
});

/// What the options screen can say about Requestline right now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Requestline or ArrowCloud is turned off.
    #[default]
    Off,
    /// The chosen side has no joined, signed-in ArrowCloud profile.
    NoKey,
    /// Getting a ticket or connecting.
    Checking,
    Linked {
        page: String,
        requests_open: bool,
    },
    /// The ArrowCloud account has no Requestline page yet.
    NotSetUp,
    /// ArrowCloud rejected the key.
    BadKey,
    /// The server dropped the protocol this build speaks.
    Upgrade,
    /// Can't reach the server; reconnecting.
    Unreachable,
}

impl Status {
    /// Retrying can't change these until the account, key or build does.
    #[must_use]
    pub const fn is_final(&self) -> bool {
        matches!(self, Self::NotSetUp | Self::BadKey | Self::Upgrade)
    }
}

/// One request in the page's queue: what the game needs to find and credit it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueEntry {
    pub id: String,
    /// `Pack/SongDir`, the same id the library upload uses.
    pub song_id: String,
    pub title: String,
    /// The requester's ArrowCloud alias.
    pub name: String,
    /// The chart asked for; `None` leaves the choice to the player.
    pub chart: Option<RequestedChart>,
}

/// The chart a viewer picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestedChart {
    pub hash: String,
}

/// The page's queue as the server last sent it, first to play first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueSnapshot {
    /// Changes whenever the queue does, including when it's forgotten.
    pub generation: u64,
    pub entries: Vec<QueueEntry>,
}

/// What the game tells the worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Check that the server has this machine's library.
    SyncLibrary,
    /// A song started (not a restart): its first request leaves the queue.
    Started {
        song_id: String,
        chart_hash: String,
        at: Instant,
    },
    /// A started song was passed or failed, or `quit`: backed out of before
    /// the end, which puts its request back in line.
    Ended {
        song_id: String,
        quit: bool,
        at: Instant,
    },
    /// Open or close the page's requests. Dropped unless linked.
    SetOpen(bool),
    /// Take a request off the queue without playing it. Dropped unless linked.
    Remove(String),
}

/// What the worker publishes, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// Every status but `Linked` also means there is no queue.
    Status(Status),
    /// The whole queue while linked, published when it changes.
    Queue(Vec<QueueEntry>),
    /// Requests that arrived while linked, oldest first. Never the queue that
    /// was already there when the socket (re)connected.
    Arrived(Vec<QueueEntry>),
}

/// The ticket call's base URL: ArrowCloud unless overridden for testing.
fn base_url() -> String {
    std::env::var(ENV_BASE_URL_OVERRIDE)
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| crate::arrowcloud::api_base_url().to_owned())
}

/// Maps the ticket call's answer.
fn ticket_from_response(status: u16, body: &str) -> Result<Ticket, TargetError> {
    match status {
        200 => decode_ticket(body).map_err(|error| {
            warn!("Could not read the Requestline ticket: {error}");
            TargetError::Unreachable
        }),
        401 | 403 => Err(TargetError::BadKey),
        404 => Err(TargetError::NoPage),
        426 => Err(TargetError::Upgrade),
        status => {
            warn!(
                "Requestline ticket call answered {status}: {}",
                network::log_body_snippet(body)
            );
            Err(TargetError::Unreachable)
        }
    }
}

fn fetch_ticket(api_key: &str) -> Result<Ticket, TargetError> {
    let bearer = format!("Bearer {api_key}");
    let response = network::get_agent()
        .post(format!("{}/v1/requestline/ticket", base_url()))
        .header("Authorization", &bearer)
        .http_status_as_error(false)
        .send([])
        .map_err(|error| {
            warn!("Could not reach ArrowCloud for a Requestline ticket: {error}");
            TargetError::Unreachable
        })?;
    let status = response.status().as_u16();
    let body = network::read_text_body_or_empty(response);
    ticket_from_response(status, &body)
}

fn socket_url(ticket: &Ticket) -> String {
    let separator = if ticket.web_socket_url.contains('?') {
        '&'
    } else {
        '?'
    };
    format!(
        "{}{separator}ticket={}",
        ticket.web_socket_url,
        percent_encode(&ticket.ticket)
    )
}

/// ArrowCloud for tickets, the song cache for the library.
struct LiveEnv<'a> {
    api_key: &'a str,
    /// `(song cache generation, JSON, hash)`, so returning to song select
    /// doesn't re-hash every song.
    cached: Option<(u64, Arc<Vec<u8>>, String)>,
}

impl Env for LiveEnv<'_> {
    fn target(&mut self) -> Result<Target, TargetError> {
        let ticket = fetch_ticket(self.api_key)?;
        Ok(Target {
            url: socket_url(&ticket),
            page_name: ticket.page_name,
        })
    }

    fn library(&mut self) -> Option<LocalLibrary> {
        let generation = deadsync_simfile::runtime_cache::song_cache_generation();
        if let Some((cached_generation, json, hash)) = &self.cached
            && *cached_generation == generation
        {
            return Some(LocalLibrary {
                json: json.clone(),
                hash: hash.clone(),
            });
        }
        let built = library::collect_library();
        if built.songs.is_empty() {
            return None;
        }
        let json = Arc::new(library::library_json(&built));
        let hash = library::library_hash(&json);
        self.cached = Some((generation, json.clone(), hash.clone()));
        Some(LocalLibrary { json, hash })
    }

    fn uploader(&self) -> Uploader {
        Arc::new(|url: &str, bytes: Vec<u8>| {
            // A presigned URL grants access by itself: no Authorization header.
            UPLOAD_AGENT
                .put(url)
                .header("Content-Type", "application/gzip")
                .http_status_as_error(false)
                .send(&bytes)
                .map(|response| response.status().as_u16())
                .map_err(|error| error.to_string())
        })
    }
}

/// Blocks only its dedicated worker until `cancel` is set or `commands`
/// disconnects. Publishes a final status (`NotSetUp`, `BadKey`, `Upgrade`)
/// and returns when retrying can't help; the caller decides when to try again.
pub fn run(
    api_key: &str,
    commands: &Receiver<Command>,
    cancel: &AtomicBool,
    mut publish: impl FnMut(Update),
) {
    let env = LiveEnv {
        api_key,
        cached: None,
    };
    connection::run(env, commands, cancel, &Timing::default(), &mut publish);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_answers_map_to_outcomes() {
        assert_eq!(
            ticket_from_response(
                200,
                r#"{"ticket":"9f2c","expiresIn":60,"webSocketUrl":"wss://requestline.arrowcloud.dance/ws","pageName":"Wafles"}"#
            ),
            Ok(Ticket {
                ticket: "9f2c".into(),
                web_socket_url: "wss://requestline.arrowcloud.dance/ws".into(),
                page_name: Some("Wafles".into()),
            })
        );
        assert_eq!(
            ticket_from_response(200, "nope"),
            Err(TargetError::Unreachable)
        );
        assert_eq!(
            ticket_from_response(401, r#"{"error":"x"}"#),
            Err(TargetError::BadKey)
        );
        assert_eq!(ticket_from_response(403, ""), Err(TargetError::BadKey));
        assert_eq!(
            ticket_from_response(
                404,
                r#"{"error":"Set up a Requestline page first","code":"no-page","setupUrl":"https://requestline.arrowcloud.dance/setup"}"#
            ),
            Err(TargetError::NoPage)
        );
        assert_eq!(ticket_from_response(426, ""), Err(TargetError::Upgrade));
        for status in [500, 503, 504] {
            assert_eq!(
                ticket_from_response(status, ""),
                Err(TargetError::Unreachable)
            );
        }
    }

    #[test]
    fn socket_url_carries_the_encoded_ticket() {
        let ticket = |t: &str, url: &str| Ticket {
            ticket: t.into(),
            web_socket_url: url.into(),
            page_name: None,
        };
        assert_eq!(
            socket_url(&ticket("3f2a", "wss://requestline.arrowcloud.dance/ws")),
            "wss://requestline.arrowcloud.dance/ws?ticket=3f2a"
        );
        assert_eq!(
            socket_url(&ticket("a b/+", "wss://h/ws?x=1")),
            "wss://h/ws?x=1&ticket=a%20b%2F%2B"
        );
    }

    #[test]
    fn final_statuses_are_the_ones_retrying_cannot_fix() {
        let finals = [Status::NotSetUp, Status::BadKey, Status::Upgrade];
        assert!(finals.iter().all(Status::is_final));
        let linked = Status::Linked {
            page: String::new(),
            requests_open: true,
        };
        for status in [
            Status::Off,
            Status::NoKey,
            Status::Checking,
            linked,
            Status::Unreachable,
        ] {
            assert!(!status.is_final(), "{status:?}");
        }
    }
}
