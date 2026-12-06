use deadlib_serialize::{
    json::{self, Value},
    json_decode_struct,
};

#[derive(Clone, Debug)]
pub(crate) struct SearchResult {
    pub(crate) id: u64,
    pub(crate) songs_count: usize,
    pub(crate) matching_songs: Vec<String>,
}

json_decode_struct!(impl<'de> SearchResult, "SearchResult", {
    id: required => "id",
    songs_count: default => "songs_count",
    matching_songs: default => "matching_songs",
});

pub(crate) struct SearchResponse {
    pub(crate) results: Vec<SearchResult>,
}

json_decode_struct!(impl<'de> SearchResponse, "SearchResponse", {
    results: default => "results",
});

pub(crate) struct ExactResult {
    pub(crate) id: u64,
    pub(crate) name: String,
    /// A list of game names on every response seen; read loosely all the
    /// same, so an odd one costs the pack its type rather than the search.
    pub(crate) types: Option<Value>,
    pub(crate) songs_count: usize,
    pub(crate) matching_songs: Vec<String>,
}

json_decode_struct!(impl<'de> ExactResult, "ExactResult", {
    id: required => "id",
    name: default => "name",
    types: default => "type",
    songs_count: default => "songs_count",
    matching_songs: default => "matching_songs",
});

pub(crate) struct ExactResponse {
    pub(crate) results: Vec<ExactResult>,
}

json_decode_struct!(impl<'de> ExactResponse, "ExactResponse", {
    results: default => "results",
});

/// A pack the site credits somebody in, by their whole credit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CreditPack {
    pub(crate) id: u64,
    pub(crate) name: String,
    /// The games the site says it charts for -- `dance`, `pump` -- or `None`
    /// when it says nothing.
    pub(crate) types: Option<Vec<String>>,
    pub(crate) songs_count: usize,
    /// The songs in it credited to them, by title.
    pub(crate) matching_songs: Vec<String>,
}

impl CreditPack {
    /// Whether it is a pack for a dance pad at all. A pack the site gives no
    /// type is kept, as the relay kept it: absent data is not a foreign game.
    pub(crate) fn is_dance(&self) -> bool {
        self.types.as_ref().is_none_or(|types| {
            types
                .iter()
                .any(|kind| kind.trim().eq_ignore_ascii_case("dance"))
        })
    }
}

pub(crate) fn parse_exact_credit(body: &str) -> Result<Vec<CreditPack>, String> {
    let parsed: ExactResponse =
        json::decode_str(body).map_err(|error| format!("search response: {error}"))?;
    Ok(parsed
        .results
        .into_iter()
        .map(|result| CreditPack {
            id: result.id,
            name: result.name,
            types: match result.types {
                Some(Value::Array(kinds)) => Some(
                    kinds
                        .into_iter()
                        .filter_map(|kind| match kind {
                            Value::String(kind) => Some(kind),
                            _ => None,
                        })
                        .collect(),
                ),
                Some(Value::String(kind)) => Some(vec![kind]),
                _ => None,
            },
            songs_count: result.songs_count,
            matching_songs: result.matching_songs,
        })
        .collect())
}

pub(crate) fn parse_search(body: &str) -> Result<Vec<SearchResult>, String> {
    let parsed: SearchResponse =
        json::decode_str(body).map_err(|error| format!("search response: {error}"))?;
    Ok(parsed.results)
}
