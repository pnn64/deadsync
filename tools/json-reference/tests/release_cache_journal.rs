//! Exact pre-migration updater schemas vs the application's actual native wire module.
#![cfg(feature = "updater-schemas")]
#![allow(dead_code)]

#[derive(Debug)]
pub enum UpdaterError {
    Parse(String),
}

#[path = "../../../crates/deadsync-updater/src/wire.rs"]
mod native;
mod old {
    use crate::UpdaterError;
    use deadsync_version::Version;
    use serde::{Deserialize, Serialize};
    use std::{
        fmt::{self, Formatter},
        path::PathBuf,
    };
    #[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
    #[serde(rename = "RawAsset", expecting = "struct RawAsset")]
    pub struct ReleaseAsset {
        pub name: String,
        pub browser_download_url: String,
        pub size: u64,
        /// Optional GitHub-supplied digest (e.g. `"sha256:abcdef..."`) captured
        /// from the release API.  Surfaced in the confirm overlay so users can
        /// see what the binary will be verified against.
        #[serde(default)]
        pub digest: Option<String>,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct ReleaseInfo {
        pub tag: String,
        pub version: Version,
        pub html_url: String,
        pub body: String,
        pub published_at: Option<String>,
        pub assets: Vec<ReleaseAsset>,
    }
    #[derive(Deserialize)]
    struct RawRelease {
        tag_name: String,
        html_url: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        published_at: Option<String>,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        prerelease: bool,
        #[serde(default)]
        assets: Vec<ReleaseAsset>,
    }

    /// Convert a deserialized [`RawRelease`] into a [`ReleaseInfo`],
    /// returning the original tag when it is not valid semver. Shared by the
    /// single-release and list parsers so they agree on field mapping.
    fn release_info_from_raw(raw: RawRelease) -> Result<ReleaseInfo, String> {
        let Some(version) = deadsync_version::parse_release_tag(&raw.tag_name) else {
            return Err(raw.tag_name);
        };
        Ok(ReleaseInfo {
            tag: raw.tag_name,
            version,
            html_url: raw.html_url,
            body: raw.body,
            published_at: raw.published_at,
            assets: raw.assets,
        })
    }

    /// Parse a GitHub Releases JSON payload into [`ReleaseInfo`].
    ///
    /// Unknown tags (those that don't parse as semver) cause this to return
    /// `Err(UpdaterError::Parse(..))` rather than silently dropping the result,
    /// because the alternative (treating an unparseable tag as "up to date")
    /// would mask CI mistakes.
    pub fn parse_release_json(bytes: &[u8]) -> Result<ReleaseInfo, UpdaterError> {
        let raw: RawRelease =
            serde_json::from_slice(bytes).map_err(|err| UpdaterError::Parse(err.to_string()))?;
        release_info_from_raw(raw)
            .map_err(|tag| UpdaterError::Parse(format!("tag '{tag}' is not valid semver")))
    }

    /// Parse a GitHub *list* releases JSON payload (a JSON array) into
    /// [`ReleaseInfo`]s.
    ///
    /// Unlike [`parse_release_json`], this is lenient: draft releases,
    /// prereleases, and entries whose tag isn't valid semver are silently
    /// dropped rather than failing the whole parse.  The rollback picker
    /// only ever offers stable, parseable versions, so a single odd tag in
    /// the feed must not break the list.  The returned order matches the
    /// server's (newest first); callers sort/filter as needed.
    pub fn parse_releases_json(bytes: &[u8]) -> Result<Vec<ReleaseInfo>, UpdaterError> {
        serde_json::from_slice::<ReleaseFeed>(bytes)
            .map(|feed| feed.0)
            .map_err(|err| UpdaterError::Parse(err.to_string()))
    }

    struct ReleaseFeed(Vec<ReleaseInfo>);

    impl<'de> Deserialize<'de> for ReleaseFeed {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct FeedVisitor;

            impl<'de> serde::de::Visitor<'de> for FeedVisitor {
                type Value = ReleaseFeed;

                fn expecting(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
                    formatter.write_str("a sequence")
                }

                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    mut seq: A,
                ) -> Result<ReleaseFeed, A::Error> {
                    let mut infos = Vec::new();
                    while let Some(raw) = seq.next_element::<RawRelease>()? {
                        if !raw.draft
                            && !raw.prerelease
                            && let Ok(info) = release_info_from_raw(raw)
                        {
                            infos.push(info);
                        }
                    }
                    Ok(ReleaseFeed(infos))
                }
            }

            deserializer.deserialize_seq(FeedVisitor)
        }
    }

    #[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct CachedAsset {
        pub name: String,
        pub browser_download_url: String,
        #[serde(default)]
        pub size: u64,
        #[serde(default)]
        pub digest: Option<String>,
    }
    #[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct CachedRelease {
        pub tag: String,
        #[serde(default)]
        pub html_url: String,
        #[serde(default)]
        pub body: String,
        #[serde(default)]
        pub published_at: Option<String>,
        #[serde(default)]
        pub assets: Vec<CachedAsset>,
    }
    #[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct UpdaterCache {
        /// Tag string of the last release we successfully classified.
        /// Informational; persisted alongside the `ETag` so the cache file
        /// records both the conditional-request key and the release it
        /// applied to.
        #[serde(default)]
        pub last_seen_tag: Option<String>,
        #[serde(default)]
        pub etag: Option<String>,
        /// Last release we classified as [`UpdateState::Available`].  Set
        /// when a `Fresh` poll yields `Available`, cleared on `UpToDate`,
        /// left untouched on `UnknownLatest`.  Lets a 304 (or an offline
        /// startup) re-materialize the banner without re-fetching.
        #[serde(default)]
        pub cached_release: Option<CachedRelease>,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum JournalState {
        Applying,
        Applied,
    }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Op {
        /// Where the new file currently lives (under the staging dir).
        pub staged: PathBuf,
        /// The final install location to overwrite.
        pub target: PathBuf,
        /// `<target>.deadsync-bak-<token>` — only meaningful when
        /// `target_existed` is true.
        pub backup: PathBuf,
        /// Was there a file at `target` when planning ran?  When false,
        /// recovery from `Applying` removes any newly-installed file at
        /// `target`; it does not try to restore a backup that was never
        /// created.
        pub target_existed: bool,
    }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Journal {
        pub version: u32,
        pub state: JournalState,
        /// 32-hex-character per-apply random token.  Embedded in
        /// `staging_dir`'s basename and in every `Op::backup` suffix; used
        /// during validation to reject tampered or reused entries.
        pub token: String,
        /// Absolute path to the staging dir.  Must be a direct child of
        /// the install root and named `STAGING_PREFIX + token`.
        pub staging_dir: PathBuf,
        pub ops: Vec<Op>,
    }
}

use deadlib_serialize::json;
use std::path::PathBuf;

fn release(input: &[u8]) {
    assert_eq!(
        format!("{:?}", old::parse_release_json(input)),
        format!("{:?}", native::parse_release_json(input)),
        "{:?}",
        String::from_utf8_lossy(input)
    );
}
fn feed(input: &[u8]) {
    assert_eq!(
        format!("{:?}", old::parse_releases_json(input)),
        format!("{:?}", native::parse_releases_json(input)),
        "{:?}",
        String::from_utf8_lossy(input)
    );
}
fn same_error(a: serde_json::Error, b: json::DecodeError, input: &[u8]) {
    assert_eq!(
        a.to_string(),
        b.to_string(),
        "{:?}",
        String::from_utf8_lossy(input)
    );
    assert_eq!(
        (a.line(), a.column(), a.is_data(), a.is_eof(), a.is_syntax()),
        (b.line(), b.column(), b.is_data(), b.is_eof(), b.is_syntax())
    );
}
fn cache(input: &[u8]) {
    match (
        serde_json::from_slice::<old::UpdaterCache>(input),
        json::decode_slice::<native::UpdaterCache>(input),
    ) {
        (Ok(a), Ok(b)) => {
            assert_eq!(serde_json::to_vec(&a).unwrap(), json::to_vec(&b));
            assert_eq!(
                serde_json::to_vec_pretty(&a).unwrap(),
                json::to_vec_pretty(&b)
            );
        }
        (Err(a), Err(b)) => same_error(a, b, input),
        (a, b) => panic!(
            "{:?}: reference {a:?}, native {b:?}",
            String::from_utf8_lossy(input)
        ),
    }
}
fn journal(input: &[u8]) {
    match (
        serde_json::from_slice::<old::Journal>(input),
        json::decode_slice::<native::Journal>(input),
    ) {
        (Ok(a), Ok(b)) => assert_eq!(
            serde_json::to_vec_pretty(&a).unwrap(),
            native::journal_bytes(&b).unwrap()
        ),
        (Err(a), Err(b)) => same_error(a, b, input),
        (a, b) => panic!(
            "{:?}: reference {a:?}, native {b:?}",
            String::from_utf8_lossy(input)
        ),
    }
}

#[test]
fn updater_release_fixtures_and_diagnostics() {
    let latest =
        include_bytes!("../../../crates/deadsync-updater/src/fixtures/latest_release.json");
    let list = include_bytes!("../../../crates/deadsync-updater/src/fixtures/releases_list.json");
    release(latest);
    feed(list);
    for input in [
        r#"{"tag_name":"v1.2.3","html_url":"url"}"#,
        r#"{"tag_name":"invalid","html_url":"url"}"#,
        r#"{"tag_name":"v1.2.3","html_url":"url","assets":[["file","url",42]]}"#,
        r#"["v1.2.3","url"]"#,
        r#"["v1.2.3"]"#,
        r#"[]"#,
        r#"{}"#,
        "null",
        r#"{"tag_name":"v1.2.3","html_url":"url","assets":[{"name":"file","browser_download_url":"url","size":1}]}"#,
        r#"{"tag_name":"v1.2.3","html_url":"url","assets":[{"name":"file","browser_download_url":"url"}]}"#,
        r#"{"tag_name":"v1.2.3","html_url":"url","assets":[{"name":"file","browser_download_url":"url","size":"1"}]}"#,
        r#"{"tag_name":"v1.2.3","html_url":"url","assets":[{}]}"#,
        r#"{"tag_name":"v1.2.3","html_url":"url","body":null}"#,
        r#"{"tag_name":"v1.2.3","html_url":"url","unknown":{"data":[true,[],{"str":"\ud800","num":1e999}]}}"#,
        r#"{"tag_name":"v1.2.3","tag_name":"v1.2.4","html_url":"url"}"#,
        r#"{"\u0074ag_name":"v1.2.3","html_url":"url","published_at":null}"#,
        r#"{"tag_name":"v1.2.3","html_url":"url","body":"café 🎵\n\u00e9","draft":true,"prerelease":false,"published_at":"time","assets":[{"name":"file","browser_download_url":"url","size":42,"digest":null}]}"#,
    ] {
        release(input.as_bytes());
        for end in 0..input.len() {
            release(&input.as_bytes()[..end]);
        }
        let list = format!("[{input}]");
        feed(list.as_bytes());
    }
    let list = r#"[{"tag_name":"v2.0.0","html_url":"url"},{"tag_name":"v1.9.0","html_url":"url","draft":true},{"tag_name":"v1.8.0","html_url":"url","prerelease":true},{"tag_name":"bad","html_url":"url"},{"tag_name":"v1.7.0","html_url":"url"}]"#;
    for end in 0..=list.len() {
        feed(&list.as_bytes()[..end]);
    }
}

#[test]
fn persisted_cache_legacy_and_malformed_input() {
    for input in [
        "{}",
        "[]",
        "[null,null]",
        r#"{"last_seen_tag":"v1.2.3","etag":"W/\"abc\""}"#,
        r#"{"cached_release":{"tag":"v1.2.3"}}"#,
        r#"{"cached_release":{"tag":"v1.2.3","assets":[{"name":"file","browser_download_url":"url"}]}}"#,
        r#"{"cached_release":{"assets":[]}}"#,
        r#"{"cached_release":{"tag":"v1.2.3","assets":[{}]}}"#,
        r#"{"cached_release":{"tag":"v1.2.3","body":null}}"#,
        r#"{"cached_release":null,"cached_release":null}"#,
        r#"{"cached_release":["v1.2.3"]}"#,
        r#"{"cached_release":[]}"#,
        r#"{"cached_release":{"tag":"v1.2.3","assets":[["file","url"]]}}"#,
        r#"{"cached_release":{"tag":"v1.2.3","assets":[["file"]]}}"#,
        r#"{"cached_release":{"tag":"v1.2.3","assets":[{"name":"file","browser_download_url":"url","size":42,"digest":"sha256:abc"}],"unknown":[{}]}}"#,
    ] {
        cache(input.as_bytes());
        for end in 0..input.len() {
            cache(&input.as_bytes()[..end]);
        }
    }
}

#[test]
fn journal_wire_format_and_diagnostics() {
    let saved = old::Journal {
        version: 1,
        state: old::JournalState::Applying,
        token: "example".into(),
        staging_dir: PathBuf::from(r#"C:\Games\Deadsync\staging"#),
        ops: vec![old::Op {
            staged: PathBuf::from(r#"C:\Games\Deadsync\staging\café.txt"#),
            target: PathBuf::from(r#"C:\Games\Deadsync\café.txt"#),
            backup: PathBuf::from(r#"C:\Games\Deadsync\café.txt.backup"#),
            target_existed: true,
        }],
    };
    let pretty = serde_json::to_vec_pretty(&saved).unwrap();
    for end in 0..=pretty.len() {
        journal(&pretty[..end]);
    }
    for input in [
        r#"{"version":1,"state":"applied","token":"x","staging_dir":"stage","ops":[]}"#,
        r#"[1,"applying","x","stage",[]]"#,
        r#"[1,"applying","x","stage",[["a","b","c",true]]]"#,
        r#"[1,{"applied":null},"x","stage",[]]"#,
        r#"[1,"unknown","x","stage",[]]"#,
        r#"[1,"applying","x",null,[]]"#,
        r#"[1,"applying","x",23,[]]"#,
        r#"[1,"applying","x","stage",[{"staged":true}]]"#,
        r#"[1,"applying","x","stage",[{"staged":"a","target":"b","backup":"c"}]]"#,
        r#"{"version":1,"state":"applied","token":"x","staging_dir":"stage","ops":[],"future":{"a":["\ud800",1e99999]}}"#,
        r#"{"version":1,"version":1}"#,
        "{}",
        "[]",
    ] {
        journal(input.as_bytes());
        for end in 0..input.len() {
            journal(&input.as_bytes()[..end]);
        }
    }
}

#[test]
#[cfg(any(unix, windows))]
fn journal_rejects_unrepresentable_paths() {
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(vec![0xff]))
    };
    #[cfg(windows)]
    let path = {
        use std::os::windows::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_wide(&[0xd800]))
    };
    let mut old = old::Journal {
        version: 1,
        state: old::JournalState::Applying,
        token: "x".into(),
        staging_dir: path.clone(),
        ops: vec![],
    };
    let mut native = native::Journal {
        version: 1,
        state: native::JournalState::Applying,
        token: "x".into(),
        staging_dir: path.clone(),
        ops: vec![],
    };
    assert_eq!(
        serde_json::to_vec_pretty(&old).unwrap_err().to_string(),
        native::journal_bytes(&native).unwrap_err()
    );
    old.staging_dir = "stage".into();
    native.staging_dir = "stage".into();
    old.ops.push(old::Op {
        staged: "a".into(),
        target: path.clone(),
        backup: "b".into(),
        target_existed: false,
    });
    native.ops.push(native::Op {
        staged: "a".into(),
        target: path,
        backup: "b".into(),
        target_existed: false,
    });
    assert_eq!(
        serde_json::to_vec_pretty(&old).unwrap_err().to_string(),
        native::journal_bytes(&native).unwrap_err()
    );
}
