//! The local beginner verdict and unlock cache JSON formats.
use deadlib_serialize::json::{self, Decode, DecodeResult, Encode, Reader, Writer};
use std::{borrow::Cow, collections::HashMap};

struct Verdicts(HashMap<u64, bool>);

impl<'a> Decode<'a> for Verdicts {
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.object("a map", |object| {
            let mut verdicts = HashMap::new();
            while let Some(key) = object.next_key()? {
                // Even an unrecognized key must carry a valid boolean.
                let verdict = object.value()?;
                let Ok(id) = key.parse::<u64>() else {
                    continue;
                };
                let bytes = key.as_bytes();
                if bytes[0] == b'+' || (bytes.len() > 1 && bytes[0] == b'0') {
                    // The writer emits canonical decimal keys. Older or manually
                    // edited files may have multiple string spellings of one ID.
                    // Keep their distinct raw keys until projection, just as the
                    // original string map did. Duplicate raw keys are last-wins;
                    // collisions between spellings follow the randomized map's
                    // iteration order rather than document order.
                    let mut raw: HashMap<String, bool> = verdicts
                        .into_iter()
                        .map(|(id, verdict): (u64, bool)| (id.to_string(), verdict))
                        .collect();
                    raw.insert(key.into_owned(), verdict);
                    while let Some(key) = object.next_owned_key()? {
                        raw.insert(key, object.value()?);
                    }
                    return Ok(Self(
                        raw.into_iter()
                            .filter_map(|(key, verdict)| key.parse().ok().map(|id| (id, verdict)))
                            .collect(),
                    ));
                }
                verdicts.insert(id, verdict);
            }
            Ok(Self(verdicts))
        })
    }
}

pub(crate) fn decode_verdicts(text: &str) -> HashMap<u64, bool> {
    json::decode_str::<Verdicts>(text)
        .map(|verdicts| verdicts.0)
        .unwrap_or_default()
}

struct VerdictWriter<'a>(&'a HashMap<u64, bool>);

impl Encode for VerdictWriter<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.u64_bool_map(self.0);
    }
}

/// Worst-case compact output for at most four verdicts.
pub(crate) const VERDICT_SCRATCH_BYTES: usize = 4 * 29 + 1;

pub(crate) fn encode_verdicts<'a>(
    verdicts: &HashMap<u64, bool>,
    scratch: &'a mut [u8; VERDICT_SCRATCH_BYTES],
) -> Cow<'a, str> {
    if let Some(text) = json::encode_u64_bool_map_into(scratch, verdicts) {
        return Cow::Borrowed(text);
    }
    let mut text = String::new();
    json::append(&mut text, &VerdictWriter(verdicts));
    Cow::Owned(text)
}

pub type UnlockCache = HashMap<String, HashMap<String, bool>>;

pub struct UnlockCacheFile(pub UnlockCache);

impl<'a> Decode<'a> for UnlockCacheFile {
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        // A typical URL plus its destinations occupies around 128 bytes.
        // Cap the hint so a large or malformed document cannot cause an
        // excessive speculative allocation.
        let capacity = (reader.remaining_len() / 128).min(1024);
        reader.object("a map", |object| {
            let mut cache = HashMap::with_capacity(capacity);
            while let Some(key) = object.next_owned_key()? {
                cache.insert(key, object.value()?);
            }
            Ok(Self(cache))
        })
    }
}

impl Encode for UnlockCacheFile {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        self.0.encode(writer);
    }
}

pub(crate) fn decode_unlocks(text: &str) -> Result<UnlockCache, String> {
    if text == "{}" {
        return Ok(HashMap::new());
    }
    json::decode_str::<UnlockCacheFile>(text)
        .map(|file| file.0)
        .map_err(|error| error.to_string())
}

pub(crate) fn encode_unlocks(cache: &UnlockCache) -> Cow<'static, str> {
    if cache.is_empty() {
        Cow::Borrowed("{}")
    } else {
        Cow::Owned(json::to_string(cache))
    }
}
