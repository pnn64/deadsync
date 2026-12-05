//! Release feed, cache and recovery journal JSON schemas.
use crate::UpdaterError;
use deadlib_serialize::{
    json::{self, Decode, DecodeResult, Encode, Reader, Writer},
    json_decode_struct, json_field,
};
use deadsync_version::Version;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
    /// Optional GitHub-supplied digest (e.g. `"sha256:abcdef..."`) captured
    /// from the release API.  Surfaced in the confirm overlay so users can
    /// see what the binary will be verified against.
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

json_decode_struct!(impl<'a> ReleaseAsset, "RawAsset", {
    name: required => "name",
    browser_download_url: required => "browser_download_url",
    size: required => "size",
    digest: default => "digest",
});

struct RawRelease {
    tag_name: String,
    html_url: String,
    body: String,
    published_at: Option<String>,
    draft: bool,
    prerelease: bool,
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
        json::decode_slice(bytes).map_err(|err| UpdaterError::Parse(err.to_string()))?;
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
    json::decode_slice::<ReleaseFeed>(bytes)
        .map(|feed| feed.0)
        .map_err(|err| UpdaterError::Parse(err.to_string()))
}

struct ReleaseFeed(Vec<ReleaseInfo>);

impl<'a> Decode<'a> for ReleaseFeed {
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.sequence("a sequence", |sequence| {
            let mut infos = Vec::new();
            while let Some(raw) = sequence.next_element::<RawRelease>()? {
                if !raw.draft
                    && !raw.prerelease
                    && let Ok(info) = release_info_from_raw(raw)
                {
                    infos.push(info);
                }
            }
            Ok(Self(infos))
        })
    }
}

json_decode_struct!(impl<'a> RawRelease, "RawRelease", {
    tag_name: required => "tag_name",
    html_url: required => "html_url",
    body: default => "body",
    published_at: default => "published_at",
    draft: default => "draft",
    prerelease: default => "prerelease",
    assets: default => "assets",
});

/// Minimal serializable mirror of [`ReleaseAsset`].  Lives in the
/// persisted cache so a `304 Not Modified` on the next launch can
/// restore the previously-seen [`crate::UpdateState::Available`] without an
/// extra network round-trip and without losing the `Available` snapshot
/// to GitHub's 60/hr unauthenticated rate limit.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct CachedAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
    pub digest: Option<String>,
}

/// Minimal serializable mirror of [`ReleaseInfo`].  Excludes the
/// derived [`Version`] (re-parsed from `tag` on load) so an
/// out-of-band tag rename in the cache file just demotes us to "no
/// snapshot available" rather than a deserialization failure.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct CachedRelease {
    pub tag: String,
    pub html_url: String,
    pub body: String,
    pub published_at: Option<String>,
    pub assets: Vec<CachedAsset>,
}

/// Persisted-across-launches cache. Unknown fields from a future build
/// are ignored so that the JSON file remains backwards-compatible.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct UpdaterCache {
    /// Tag string of the last release we successfully classified.
    /// Informational; persisted alongside the `ETag` so the cache file
    /// records both the conditional-request key and the release it
    /// applied to.
    pub last_seen_tag: Option<String>,
    pub etag: Option<String>,
    /// Last release we classified as [`crate::UpdateState::Available`].  Set
    /// when a `Fresh` poll yields `Available`, cleared on `UpToDate`,
    /// left untouched on `UnknownLatest`.  Lets a 304 (or an offline
    /// startup) re-materialize the banner without re-fetching.
    pub cached_release: Option<CachedRelease>,
}

json_decode_struct!(impl<'a> CachedAsset, "CachedAsset", {
    name: required => "name",
    browser_download_url: required => "browser_download_url",
    size: default => "size",
    digest: default => "digest",
});

impl Encode for CachedAsset {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("name"), &self.name);
            object.field_name(
                json_field!("browser_download_url"),
                &self.browser_download_url,
            );
            object.field_name(json_field!("size"), &self.size);
            object.field_name(json_field!("digest"), &self.digest);
        });
    }
}

json_decode_struct!(impl<'a> CachedRelease, "CachedRelease", {
    tag: required => "tag",
    html_url: default => "html_url",
    body: default => "body",
    published_at: default => "published_at",
    assets: default => "assets",
});

impl Encode for CachedRelease {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("tag"), &self.tag);
            object.field_name(json_field!("html_url"), &self.html_url);
            object.field_name(json_field!("body"), &self.body);
            object.field_name(json_field!("published_at"), &self.published_at);
            object.field_name(json_field!("assets"), &self.assets);
        });
    }
}

json_decode_struct!(impl<'a> UpdaterCache, "UpdaterCache", {
    last_seen_tag: default => "last_seen_tag",
    etag: default => "etag",
    cached_release: default => "cached_release",
});

impl Encode for UpdaterCache {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("last_seen_tag"), &self.last_seen_tag);
            object.field_name(json_field!("etag"), &self.etag);
            object.field_name(json_field!("cached_release"), &self.cached_release);
        });
    }
}

/// Lifecycle of a journal file.
///
/// * `Applying` — written before any filesystem mutation.  If a crash
///   leaves the journal in this state, recovery rolls **back** any
///   per-op work that did happen (restore backups, delete partially
///   installed staged files), returning the install to its pre-apply
///   state.
/// * `Applied` — written after every per-op rename has succeeded.
///   Recovery rolls **forward**: removes the backup files and the
///   now-empty staging directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalState {
    Applying,
    Applied,
}

/// A single planned (target, backup, staged) move triple.
///
/// All paths are absolute and validated by [`Journal::validate`] to
/// live inside the install root, so a corrupted journal can never
/// instruct recovery to touch a path outside the install tree.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Persistent record of one apply attempt.  Lives on disk at
/// `{install_root}/.deadsync-update-journal.json` for the duration of
/// the apply window and is removed by [`recover`](crate::apply_journal::recover) once the apply
/// settles (forward or back).
#[derive(Debug, Clone, PartialEq, Eq)]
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

impl<'a> Decode<'a> for JournalState {
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.unit_enum(&["applying", "applied"], |name| match name {
            "applying" => Some(Self::Applying),
            "applied" => Some(Self::Applied),
            _ => None,
        })
    }
}

impl Encode for JournalState {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.string(match self {
            Self::Applying => "applying",
            Self::Applied => "applied",
        });
    }
}

json_decode_struct!(impl<'a> Op, "Op", {
    staged: required => "staged",
    target: required => "target",
    backup: required => "backup",
    target_existed: required => "target_existed",
});

json_decode_struct!(impl<'a> Journal, "Journal", {
    version: required => "version",
    state: required => "state",
    token: required => "token",
    staging_dir: required => "staging_dir",
    ops: required => "ops",
});

#[inline]
fn write_path<const PRETTY: bool>(
    writer: &mut Writer<'_, PRETTY>,
    path: &Path,
) -> Result<(), &'static str> {
    let path = path
        .to_str()
        .ok_or("path contains invalid UTF-8 characters")?;
    writer.string(path);
    Ok(())
}

// Only a successfully encoded document reaches the existing atomic write
// path. Native OS paths are checked once, never lossy-converted.
pub(super) fn journal_bytes(journal: &Journal) -> Result<Vec<u8>, &'static str> {
    json::try_to_vec_pretty(|writer| {
        writer.try_object(|object| {
            object.field_name(json_field!("version"), &journal.version);
            object.field_name(json_field!("state"), &journal.state);
            object.field_name(json_field!("token"), &journal.token);
            object.try_field_name(json_field!("staging_dir"), |writer| {
                write_path(writer, &journal.staging_dir)
            })?;
            object.try_field_name(json_field!("ops"), |writer| {
                writer.try_array(|array| {
                    for op in &journal.ops {
                        array.try_element(|writer| {
                            writer.try_object(|object| {
                                object.try_field_name(json_field!("staged"), |writer| {
                                    write_path(writer, &op.staged)
                                })?;
                                object.try_field_name(json_field!("target"), |writer| {
                                    write_path(writer, &op.target)
                                })?;
                                object.try_field_name(json_field!("backup"), |writer| {
                                    write_path(writer, &op.backup)
                                })?;
                                object
                                    .field_name(json_field!("target_existed"), &op.target_existed);
                                Ok::<(), &'static str>(())
                            })
                        })?;
                    }
                    Ok::<(), &'static str>(())
                })
            })?;
            Ok::<(), &'static str>(())
        })
    })
}
