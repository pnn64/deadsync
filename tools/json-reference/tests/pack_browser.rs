//! Pack discovery retains the previous ArrowCloud and StepManiaOnline response contracts.
#![cfg(feature = "native")]
#![allow(dead_code)]

#[path = "../../../crates/deadsync-online/src/smo_details/wire.rs"]
mod details;
#[path = "../../../crates/deadsync-online/src/popular_packs/wire.rs"]
mod popular;
#[path = "../../../crates/deadsync-online/src/smo_search/wire.rs"]
mod search;

mod old_popular {
    #[derive(Clone, Debug, PartialEq)]
    pub struct PopularPack {
        pub name: String,
        /// arrowcloud's own score. Ordering by this rather than by arrival order
        /// is what makes the ranking independent of how the walk went.
        pub popularity: f64,
        pub simfile_count: u32,
        /// The smallest banner the service offers, which is the one worth
        /// fetching for artwork nothing draws above 104px.
        pub banner_url: Option<String>,
    }

    #[derive(serde::Deserialize)]
    struct Response {
        #[serde(default)]
        data: Vec<Entry>,
        #[serde(default)]
        meta: Meta,
    }

    #[derive(Default, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Meta {
        #[serde(default)]
        has_next_page: bool,
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        name: String,
        #[serde(default)]
        popularity: f64,
        #[serde(default)]
        simfile_count: u32,
        #[serde(default)]
        banner_url: Option<String>,
        #[serde(default)]
        md_banner_url: Option<String>,
        #[serde(default)]
        sm_banner_url: Option<String>,
    }

    impl Entry {
        /// The pack and the smallest banner it actually serves.
        ///
        /// Only the flat fields. `bannerVariants` advertises much smaller JPEGs
        /// but points them at an older upload folder that answers 403, so reading
        /// it produced cards that spun forever -- see the note at the top of this
        /// file. When the small and medium fields are null, as they are for most
        /// entries, the full-size PNG is the one that exists.
        fn into_pack(self) -> PopularPack {
            PopularPack {
                name: self.name,
                popularity: self.popularity,
                simfile_count: self.simfile_count,
                banner_url: self
                    .sm_banner_url
                    .or(self.md_banner_url)
                    .or(self.banner_url),
            }
        }
    }

    pub(crate) fn parse(body: &str) -> Result<(Vec<PopularPack>, bool), String> {
        let parsed: Response =
            serde_json::from_str(body).map_err(|error| format!("ranking: {error}"))?;
        Ok((
            parsed.data.into_iter().map(Entry::into_pack).collect(),
            parsed.meta.has_next_page,
        ))
    }
}

mod old_search {
    #[derive(Clone, Debug, serde::Deserialize)]
    pub(crate) struct SearchResult {
        id: u64,
        #[serde(default)]
        songs_count: usize,
        #[serde(default)]
        matching_songs: Vec<String>,
    }

    #[derive(serde::Deserialize)]
    struct SearchResponse {
        #[serde(default)]
        results: Vec<SearchResult>,
    }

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

    #[derive(serde::Deserialize)]
    struct ExactResult {
        id: u64,
        #[serde(default)]
        name: String,
        /// A list of game names on every response seen; read loosely all the
        /// same, so an odd one costs the pack its type rather than the search.
        #[serde(default, rename = "type")]
        types: Option<serde_json::Value>,
        #[serde(default)]
        songs_count: usize,
        #[serde(default)]
        matching_songs: Vec<String>,
    }

    #[derive(serde::Deserialize)]
    struct ExactResponse {
        #[serde(default)]
        results: Vec<ExactResult>,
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
            serde_json::from_str(body).map_err(|error| format!("search response: {error}"))?;
        Ok(parsed
            .results
            .into_iter()
            .map(|result| CreditPack {
                id: result.id,
                name: result.name,
                types: match result.types {
                    Some(serde_json::Value::Array(kinds)) => Some(
                        kinds
                            .iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_owned)
                            .collect(),
                    ),
                    Some(serde_json::Value::String(kind)) => Some(vec![kind]),
                    _ => None,
                },
                songs_count: result.songs_count,
                matching_songs: result.matching_songs,
            })
            .collect())
    }

    pub(crate) fn parse_search(body: &str) -> Result<Vec<SearchResult>, String> {
        let parsed: SearchResponse =
            serde_json::from_str(body).map_err(|error| format!("search response: {error}"))?;
        Ok(parsed.results)
    }
}

mod old_details {
    const MEDIA_BASE: &str = "https://stepmaniaonline.net";
    mod column {
        pub const BANNER: usize = 0;
        pub const NAME: usize = 1;
        pub const DATE: usize = 5;
        pub const TYPES: usize = 4;
        pub const COUNT: usize = 7;
    }
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct PackDetails {
        /// Absolute URL of the pack banner, when it has one.
        pub banner_url: Option<String>,
        /// Date the pack was added to the site, `YYYY-MM-DD`. Kept as text because
        /// it is only ever compared and displayed, never arithmetic.
        pub date_added: Option<String>,
        /// Game types the pack charts for: `dance`, `pump`, `smx` and friends.
        pub chart_types: Vec<String>,
    }
    impl PackDetails {
        /// Whether this pack is *only* dance charts.
        ///
        /// Every reported game type has to be dance, not merely one of them: a pack
        /// carrying both dance and pump is a multi-game pack, and putting it in the
        /// pad view means most of what a player downloads is unplayable on a dance
        /// pad. This is the rule the ITGmania browser uses.
        ///
        /// A pack the site reported nothing for is kept. Absent data is not
        /// evidence of a foreign game, and hiding a playable pack is the worse
        /// mistake.
        pub fn is_dance_only(&self) -> bool {
            self.chart_types.is_empty() || self.chart_types.iter().all(|kind| kind == "dance")
        }

        /// The year portion of `date_added`, for the year view.
        pub fn year(&self) -> Option<u16> {
            self.date_added.as_deref()?.get(..4)?.parse().ok()
        }
    }
    pub(crate) fn parse_page(body: &str) -> Result<Vec<(u64, PackDetails)>, String> {
        let value: serde_json::Value =
            serde_json::from_str(body).map_err(|error| format!("details response: {error}"))?;
        let rows = value
            .get("data")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "details response has no data array".to_owned())?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(cells) = row.as_array() else {
                continue;
            };
            if cells.len() < column::COUNT {
                continue;
            }
            let cell = |index: usize| cells.get(index).and_then(serde_json::Value::as_str);
            let Some(name_cell) = cell(column::NAME) else {
                continue;
            };
            let Some(id) = pack_id(name_cell) else {
                continue;
            };
            out.push((
                id,
                PackDetails {
                    banner_url: cell(column::BANNER).and_then(banner_url),
                    date_added: cell(column::DATE)
                        .and_then(inner_text)
                        .filter(|value| is_iso_date(value))
                        .map(str::to_owned),
                    chart_types: cell(column::TYPES).map(chart_types).unwrap_or_default(),
                },
            ));
        }
        Ok(out)
    }
    fn pack_id(cell: &str) -> Option<u64> {
        let start = cell.find("/pack/")? + "/pack/".len();
        let rest = &cell[start..];
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        rest[..end].parse().ok()
    }
    fn banner_url(cell: &str) -> Option<String> {
        let path = attribute(cell, "data-src=\"")?;
        // The site's stand-in for a pack with no banner is an image that says
        // "NO BANNER". It is not the pack's art, so it is no art -- as the
        // original reads it.
        if path.is_empty() || path.contains("nobanner") {
            return None;
        }
        if path.starts_with("http://") || path.starts_with("https://") {
            return Some(path.to_owned());
        }
        Some(format!("{MEDIA_BASE}{path}"))
    }
    fn chart_types(cell: &str) -> Vec<String> {
        let Some(raw) = attribute(cell, "data-sort=\"") else {
            return Vec::new();
        };
        let decoded = decode_entities(raw);
        decoded
            .trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .map(|part| part.trim().trim_matches('\'').trim_matches('"').to_owned())
            .filter(|part| !part.is_empty())
            .collect()
    }
    fn attribute<'a>(cell: &'a str, prefix: &str) -> Option<&'a str> {
        let start = cell.find(prefix)? + prefix.len();
        let rest = &cell[start..];
        let end = rest.find('"')?;
        Some(&rest[..end])
    }
    fn inner_text(cell: &str) -> Option<&str> {
        let start = cell.find('>')? + 1;
        let rest = &cell[start..];
        let end = rest.find('<')?;
        let text = rest[..end].trim();
        (!text.is_empty()).then_some(text)
    }
    fn is_iso_date(value: &str) -> bool {
        value.len() == 10
            && value.as_bytes()[4] == b'-'
            && value.as_bytes()[7] == b'-'
            && value
                .bytes()
                .enumerate()
                .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    }
    fn decode_entities(raw: &str) -> String {
        raw.replace("&#x27;", "'")
            .replace("&quot;", "\"")
            .replace("&amp;", "&")
    }
}

const POPULAR: &str = r#"{
      "data": [
        {"id": 304, "name": "ITL Online 2026", "popularity": 8011.25, "simfileCount": 310,
         "bannerUrl": "https://a.test/big.png", "mdBannerUrl": null, "smBannerUrl": null},
        {"id": 86, "name": "Tech Spectrum Super", "popularity": 90.5, "simfileCount": 375,
         "bannerUrl": "https://a.test/full.png", "mdBannerUrl": null, "smBannerUrl": null,
         "bannerVariants": {
           "sm": [{"url": "https://a.test/stale_sm.jpeg", "format": "jpeg"}],
           "md": [{"url": "https://a.test/stale_md.jpeg", "format": "jpeg"}],
           "original": [], "all": []}},
        {"id": 42, "name": "Has A Small One", "popularity": 5.0, "simfileCount": 9,
         "bannerUrl": "https://a.test/full2.png",
         "mdBannerUrl": "https://a.test/md2.jpeg",
         "smBannerUrl": "https://a.test/sm2.jpeg"},
        {"id": 137, "name": "No Art At All", "popularity": 1.0, "simfileCount": 4,
         "bannerUrl": null, "mdBannerUrl": null, "smBannerUrl": null}
      ],
      "meta": {"page": 1, "limit": 100, "total": 318, "totalPages": 4, "hasNextPage": true},
      "filters": {"orderBy": "popularity", "orderDirection": "desc"}
    }"#;

const SEARCH: &str = r#"{"results": [
        {"id": 120, "name": "Ace's Picks 1 - Arrows of Amiability", "songs_count": 136,
         "type": ["dance", "pump"], "matching_songs": ["The Second Truth From The Left"]},
        {"id": 327, "name": "Bearpocalypse", "songs_count": 13, "type": ["dance"],
         "matching_songs": ["Superluminal", "To Make the End of Battle", "V.L.S.I.", "Whazamup"]},
        {"id": 9001, "name": "Pump It Up Somewhere", "songs_count": 40, "type": ["pump"],
         "matching_songs": ["Witch Doctor"]},
        {"id": 9002, "name": "Untyped", "songs_count": 2, "matching_songs": ["A", "B"]}
    ]}"#;

const DETAILS: &str = r#"{"data": [[
        "<img class=\"lazy-img\" data-src=\"/media/images/packs/abc123.jpg\">",
        "<a class=\"small\" href=\"/pack/5262\">#1 Extra-Terrestrial</a>",
        "<span data-sort=\"194849003\" class=\"small\">185.8 MB</span>",
        "<span class=\"small\">34</span>",
        "<span data-sort=\"[&#x27;dance&#x27;, &#x27;pump&#x27;]\" class=\"small\"><img alt=\"dance\"></span>",
        "<span class=\"small\">2022-08-28</span>",
        "<a href=\"/download/pack/5262/\"><strong></strong></a>"
    ]]}"#;

fn popular_native(body: &str) -> Result<(Vec<popular::PopularPack>, bool), String> {
    let page = popular::parse_response(body)?;
    Ok((
        page.data
            .into_iter()
            .map(popular::Entry::into_pack)
            .collect(),
        page.meta.has_next_page,
    ))
}

fn compare<A: std::fmt::Debug, B: std::fmt::Debug>(
    body: &str,
    old: impl FnOnce(&str) -> Result<A, String>,
    new: impl FnOnce(&str) -> Result<B, String>,
) {
    assert_eq!(
        format!("{:?}", old(body)),
        format!("{:?}", new(body)),
        "body: {body:?}"
    );
}

fn compare_prefixes<A: std::fmt::Debug, B: std::fmt::Debug>(
    body: &str,
    old: impl Fn(&str) -> Result<A, String>,
    new: impl Fn(&str) -> Result<B, String>,
) {
    for end in 0..=body.len() {
        if body.is_char_boundary(end) {
            compare(&body[..end], &old, &new);
        }
    }
    // Mutate bytes in a meaningful captured body; include JSON delimiters,
    // escapes, invalid controls, exponent bytes and ordinary ASCII.
    let mut bytes = body.as_bytes().to_vec();
    for i in 0..bytes.len() {
        let original = bytes[i];
        for byte in [b'"', b'\\', b',', b']', b'{', b'0', b'x', 0x01] {
            bytes[i] = byte;
            if let Ok(input) = std::str::from_utf8(&bytes) {
                compare(input, &old, &new);
            }
        }
        bytes[i] = original;
    }
}

#[test]
fn ranking_response_matches_reference() {
    compare_prefixes(POPULAR, old_popular::parse, popular_native);
    for body in [
        "{}",
        r#"{"data":[{"name":"no defaults"}]}"#,
        r#"{"data":[{"name":"signed zero","popularity":-0.0,"simfileCount":4294967295}]}"#,
        r#"{"data":[{"name":"two","name":"names"}]}"#,
        r#"{"data":null}"#,
        r#"{"data":[{"name":"ok","unknown":1e9999}]}"#,
        r#"[[["a",1,2,null,null,null]],[true]]"#,
    ] {
        compare(body, old_popular::parse, popular_native);
    }
}

#[test]
fn normal_and_exact_credit_searches_match_reference() {
    compare_prefixes(SEARCH, old_search::parse_search, search::parse_search);
    compare_prefixes(
        SEARCH,
        old_search::parse_exact_credit,
        search::parse_exact_credit,
    );
    for body in [
        "{}",
        r#"{"results":[{"id":1,"type":["dance",false,42,null,{},"pump",[]]},{"id":2,"type":"dance"},{"id":3,"type":1},{"id":4,"type":null}]}"#,
        r#"{"results":[{"id":1,"type":[1e9999]}]}"#,
        r#"{"results":[{"id":1,"type":["\ud800"]}]}"#,
        r#"{"results":[{"id":1,"matching_songs":null}]}"#,
        r#"{"results":[{"id":1,"type":[],"type":[]}]}"#,
        r#"[[[1,2,["song"]]]]"#,
    ] {
        compare(body, old_search::parse_search, search::parse_search);
        compare(
            body,
            old_search::parse_exact_credit,
            search::parse_exact_credit,
        );
    }
}

#[test]
fn details_projection_matches_dynamic_value_and_diagnostics() {
    compare_prefixes(DETAILS, old_details::parse_page, details::parse_page);
    for body in [
        "{}",
        "[]",
        "null",
        r#"{"data":null}"#,
        r#"{"data":[],"data":null}"#,
        r#"{"data":null,"data":[]}"#,
        r#"{"data":[1,"row",{},[],[null,null,null,null,null,null,null]]}"#,
        r#"{"data":[],"extra":1e9999}"#,
        r#"{"data":[],"extra":"\ud800"}"#,
        r#"{"data":[[null,"/pack/1",1e9999,0,null,null,0]]}"#,
        r#"{"data":[[null,"/pack/1","\ud800",0,null,null,0]]}"#,
        r#"{"data":[[null,"/pack/1",0,0,null,"\ud800",0]]}"#,
        r#"{"data":[["<img data-src=\"https://a.test/x\">","/pack/1",0,0,"<span data-sort=\"[&#x27;dance&#x27;]\">","<span>2026-02-12</span>",{},true]]}"#,
    ] {
        compare(body, old_details::parse_page, details::parse_page);
    }
    for depth in [126, 127, 128, 140] {
        let input = format!(
            "{{\"data\":[],\"extra\":{}0{}}}",
            "[".repeat(depth),
            "]".repeat(depth)
        );
        compare(&input, old_details::parse_page, details::parse_page);
    }
    // Cross the 1024-byte stack boundary and exercise complex escapes before,
    // at and after the boundary in selected and ignored string cells.
    for size in [0, 1, 1019, 1023, 1024, 1025, 4096] {
        let text = format!(
            "{}\n\t{}\"/pack/77",
            "x".repeat(size),
            char::from_u32(0x1f642).unwrap()
        );
        let json = serde_json::json!({"data":[[null,text,text,0,null,"<a>2026-01-01</a>",0]]});
        let input = serde_json::to_string(&json).unwrap();
        compare(&input, old_details::parse_page, details::parse_page);
    }
}
