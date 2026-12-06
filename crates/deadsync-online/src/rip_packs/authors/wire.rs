use crate::rip_packs::RipAuthor;
use deadlib_serialize::{json, json_decode_struct};
use std::collections::HashSet;

/// `authors.json`. Only what the picker shows is read; the rest is the
/// site's working data (packs, score, last, header counts).
struct AuthorsFile {
    authors: Vec<Entry>,
}

json_decode_struct!(impl<'de> AuthorsFile, "AuthorsFile", {
    authors: required => "authors",
});

struct Entry {
    name: String,
    popular: u32,
}

json_decode_struct!(impl<'de> Entry, "Entry", {
    name: required => "name",
    popular: default => "popular",
});

/// The list as the file ranks it. Names are trimmed, and a blank or an
/// already-listed name (case aside) is passed over.
pub(crate) fn parse(bytes: &[u8]) -> Result<Vec<RipAuthor>, String> {
    let file: AuthorsFile = json::decode_slice(bytes).map_err(|error| error.to_string())?;
    let mut seen = HashSet::with_capacity(file.authors.len());
    let authors: Vec<RipAuthor> = file
        .authors
        .into_iter()
        .filter_map(|entry| {
            let name = entry.name.trim();
            if name.is_empty() || !seen.insert(name.to_lowercase()) {
                return None;
            }
            let name = if name.len() == entry.name.len() {
                entry.name
            } else {
                name.to_owned()
            };
            Some(RipAuthor {
                name,
                popular: entry.popular,
            })
        })
        .collect();
    if authors.is_empty() {
        return Err("it names nobody".to_owned());
    }
    Ok(authors)
}
