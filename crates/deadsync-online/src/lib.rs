pub mod arrowcloud;
pub mod banners;
pub mod beginner;
mod cache_json;
pub mod downloads;
pub mod gameplay_lobby;
pub mod groovestats;
pub mod itgdb;
pub mod lobbies;
pub mod lobby_selection;
pub mod lobby_wait;
mod network;
pub mod pack_archive;
pub mod pack_page;
pub mod player_leaderboards;
pub mod popular_packs;
pub mod requestline;
pub mod rip_packs;
pub mod runtime;
pub mod score_compat;
pub mod score_import;
pub mod smo_describe;
pub mod smo_details;
pub mod smo_search;
pub mod smo_songs;
pub mod song_preview;
pub mod srpg_shop;
pub mod stepmaniaonline;
pub mod twitch;

/// Bundled per-frame online snapshots consumed by the Content Browser screen.
#[derive(Clone, Debug)]
pub struct ContentBrowserSnapshots {
    pub catalog: std::sync::Arc<stepmaniaonline::Snapshot>,
    pub details: std::sync::Arc<smo_details::DetailsSnapshot>,
    pub itgdb: std::sync::Arc<itgdb::ItgdbSnapshot>,
    pub page: std::sync::Arc<pack_page::PageSnapshot>,
    pub search: std::sync::Arc<smo_search::SearchSnapshot>,
    pub popular: std::sync::Arc<popular_packs::PopularSnapshot>,
    pub beginner: std::sync::Arc<beginner::BeginnerSnapshot>,
    pub describe: std::sync::Arc<smo_describe::DescribeSnapshot>,
    pub song_preview: std::sync::Arc<smo_songs::PreviewSnapshot>,
    pub song_installs: std::sync::Arc<smo_songs::SongInstallsSnapshot>,
    pub rip: std::sync::Arc<rip_packs::RipSnapshot>,
    pub rip_authors: std::sync::Arc<rip_packs::AuthorsSnapshot>,
    pub banner_failed: std::sync::Arc<std::collections::HashSet<u64>>,
}

impl Default for ContentBrowserSnapshots {
    fn default() -> Self {
        Self {
            catalog: std::sync::Arc::new(stepmaniaonline::Snapshot::default()),
            details: std::sync::Arc::new(smo_details::DetailsSnapshot::default()),
            itgdb: std::sync::Arc::new(itgdb::ItgdbSnapshot::default()),
            page: std::sync::Arc::new(pack_page::PageSnapshot::default()),
            search: std::sync::Arc::new(smo_search::SearchSnapshot::default()),
            popular: std::sync::Arc::new(popular_packs::PopularSnapshot::default()),
            beginner: std::sync::Arc::new(beginner::BeginnerSnapshot::default()),
            describe: std::sync::Arc::new(smo_describe::DescribeSnapshot::default()),
            song_preview: std::sync::Arc::new(smo_songs::PreviewSnapshot::default()),
            song_installs: std::sync::Arc::new(smo_songs::SongInstallsSnapshot::default()),
            rip: std::sync::Arc::new(rip_packs::RipSnapshot::default()),
            rip_authors: std::sync::Arc::new(rip_packs::AuthorsSnapshot::default()),
            banner_failed: std::sync::Arc::new(std::collections::HashSet::new()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnlineRequestError {
    Timeout,
    HttpStatus(u16),
    Request(String),
    Decode(String),
}

impl OnlineRequestError {
    #[inline(always)]
    #[must_use]
    pub const fn http_status(&self) -> Option<u16> {
        match self {
            Self::HttpStatus(status) => Some(*status),
            _ => None,
        }
    }
}

impl std::fmt::Display for OnlineRequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => f.write_str("request timed out"),
            Self::HttpStatus(status) => write!(f, "http status {status}"),
            Self::Request(message) => f.write_str(message),
            Self::Decode(message) => write!(f, "decode error: {message}"),
        }
    }
}

impl std::error::Error for OnlineRequestError {}

#[must_use]
pub fn boxed_request_error(
    prefix: &str,
    error: OnlineRequestError,
) -> Box<dyn std::error::Error + Send + Sync> {
    if let Some(status) = error.http_status() {
        return format!("{prefix} returned status {status}").into();
    }
    Box::new(error)
}

impl From<deadlib_net::NetworkError> for OnlineRequestError {
    fn from(error: deadlib_net::NetworkError) -> Self {
        match error {
            deadlib_net::NetworkError::Timeout => Self::Timeout,
            deadlib_net::NetworkError::HttpStatus(status) => Self::HttpStatus(status),
            deadlib_net::NetworkError::Request(message) => Self::Request(message),
            deadlib_net::NetworkError::Decode(message) => Self::Decode(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_error_reports_http_status() {
        assert_eq!(OnlineRequestError::HttpStatus(503).http_status(), Some(503));
        assert_eq!(OnlineRequestError::Timeout.http_status(), None);
        assert_eq!(
            OnlineRequestError::HttpStatus(503).to_string(),
            "http status 503"
        );
    }

    #[test]
    fn boxed_request_error_formats_http_status_with_prefix() {
        let error = boxed_request_error("API", OnlineRequestError::HttpStatus(429));
        assert_eq!(error.to_string(), "API returned status 429");

        let timeout = boxed_request_error("API", OnlineRequestError::Timeout);
        assert_eq!(timeout.to_string(), "request timed out");
    }
}


#[cfg(test)]
#[path = "../../../tests/support/allocations.rs"]
#[allow(dead_code)]
mod perf;
