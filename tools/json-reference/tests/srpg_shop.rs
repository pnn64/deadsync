//! SRPG shop response parity against the actual preceding Serde schemas.
#![cfg(feature = "native")]
#![allow(dead_code)]
#[path = "../../../crates/deadsync-online/src/srpg_shop/wire.rs"]
mod native;

const BASE_ORIGIN: &str = "https://srpg10.groovestats.com";
use std::fmt::{self, Display, Formatter};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SrpgShopItemKind {
    Song,
    Relic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SrpgShopItem {
    pub item_id: String,
    pub kind: SrpgShopItemKind,
    pub name: String,
    pub description: String,
    pub effect: String,
    pub cost: Option<u64>,
    pub difficulty: Option<u32>,
    pub bpm: Option<u32>,
    pub type_id: u8,
    pub owned: bool,
    pub site_downloaded: bool,
    pub downloaded: bool,
    pub download_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SrpgShopError {
    Timeout,
    HttpStatus(u16),
    Request(String),
    InvalidResponse(String),
    LoginFailed,
    MissingEntrant,
}

impl Display for SrpgShopError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => f.write_str("SRPG10 request timed out"),
            Self::HttpStatus(status) => write!(f, "SRPG10 returned HTTP {status}"),
            Self::Request(message) | Self::InvalidResponse(message) => f.write_str(message),
            Self::LoginFailed => f.write_str("SRPG10 login failed; check Username and Password"),
            Self::MissingEntrant => f.write_str("SRPG10 did not return an entrant ID"),
        }
    }
}

impl std::error::Error for SrpgShopError {}

#[derive(Debug, PartialEq, Eq)]
struct PurchaseDownload {
    name: String,
}

#[derive(Debug, PartialEq, Eq)]
struct PurchaseResult {
    errors: Vec<String>,
    download: Option<PurchaseDownload>,
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedDownload {
    item_id: String,
    name: String,
    details: String,
    url: String,
    site_downloaded: bool,
}

mod old {
    use super::{
        BASE_ORIGIN, ParsedDownload, PurchaseDownload, PurchaseResult, SrpgShopError, SrpgShopItem,
        SrpgShopItemKind,
    };
    use serde::Deserialize;
    use serde_json::{Map, Value};
    use std::borrow::Cow;

    pub(super) fn parse_purchase(body: &str) -> Result<PurchaseResult, SrpgShopError> {
        let value: Value = serde_json::from_str(body)
            .map_err(|error| SrpgShopError::InvalidResponse(error.to_string()))?;
        let errors = value
            .get("errors")
            .and_then(Value::as_array)
            .map(|errors| {
                errors
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let download = value
            .get("unlocks")
            .and_then(Value::as_object)
            .and_then(purchase_download_from_object);
        Ok(PurchaseResult { errors, download })
    }

    #[derive(Deserialize)]
    struct DownloadResponse {
        #[serde(default)]
        unlocks: Vec<DownloadRow>,
        #[serde(default)]
        errors: Vec<String>,
    }

    #[derive(Deserialize)]
    struct DownloadRow {
        id: Value,
        #[serde(default)]
        data: String,
        song: String,
        url: String,
        #[serde(default)]
        dled: u8,
    }

    pub(super) fn parse_downloads(body: &str) -> Result<Vec<ParsedDownload>, SrpgShopError> {
        let response: DownloadResponse = serde_json::from_str(body)
            .map_err(|error| SrpgShopError::InvalidResponse(error.to_string()))?;
        if !response.errors.is_empty() {
            return Err(SrpgShopError::InvalidResponse(response.errors.join(" ")));
        }
        Ok(response
            .unlocks
            .into_iter()
            .filter(|row| row.url.contains(".zip"))
            .map(|row| ParsedDownload {
                item_id: match row.id {
                    Value::String(mut id) => {
                        id.shrink_to_fit();
                        id
                    }
                    value => value_text(&value),
                },
                name: clean_owned_cell(row.song),
                details: clean_owned_cell(row.data),
                url: absolutize_url(row.url),
                site_downloaded: row.dled != 0,
            })
            .collect())
    }

    pub(super) fn parse_catalog(
        body: &str,
        shop_id: u32,
        lifetime_balance: u64,
    ) -> Result<Vec<SrpgShopItem>, SrpgShopError> {
        let mut value: Value = serde_json::from_str(body)
            .map_err(|error| SrpgShopError::InvalidResponse(error.to_string()))?;
        let rows = match &mut value {
            Value::Object(map) => object_array_mut(map, &["data", "aaData", "rows", "items"]),
            Value::Array(rows) => Some(rows),
            _ => None,
        }
        .ok_or_else(|| SrpgShopError::InvalidResponse("SRPG10 catalog has no rows".to_string()))?;
        let mut keyed_rows = Vec::with_capacity(rows.len());
        keyed_rows.extend(rows.iter_mut().map(|row| (catalog_row_key(row), row)));
        keyed_rows.sort_by_key(|(key, _)| *key);
        let mut items = Vec::with_capacity(keyed_rows.len());
        items.extend(
            keyed_rows
                .into_iter()
                .filter_map(|(_, row)| catalog_item(row, shop_id, lifetime_balance)),
        );
        Ok(items)
    }

    fn catalog_row_key(row: &Value) -> (u64, u64, u64, u64, u64) {
        (
            catalog_cell_number(row, 11),
            catalog_cell_number(row, 8),
            catalog_cell_number(row, 12),
            catalog_cell_number(row, 13),
            catalog_cell_number(row, 7),
        )
    }

    fn catalog_cell_number(row: &Value, index: usize) -> u64 {
        row.as_array()
            .and_then(|cells| cells.get(index))
            .and_then(catalog_number_with_commas)
            .unwrap_or(u64::MAX)
    }

    fn catalog_number_with_commas(value: &Value) -> Option<u64> {
        match value {
            Value::Number(number) => number.as_u64(),
            Value::String(text) if !text.contains(',') => text.parse().ok(),
            Value::String(text) => parse_u64_ignoring_commas(text),
            _ => None,
        }
    }

    fn parse_u64_ignoring_commas(text: &str) -> Option<u64> {
        let mut bytes = text.bytes().filter(|&byte| byte != b',');
        let first = bytes.next()?;
        let mut value = 0u64;
        let mut has_digit = false;
        if first != b'+' {
            value = u64::from(first.checked_sub(b'0')?);
            if value > 9 {
                return None;
            }
            has_digit = true;
        }
        for byte in bytes {
            let digit = byte.checked_sub(b'0')?;
            if digit > 9 {
                return None;
            }
            value = value.checked_mul(10)?.checked_add(u64::from(digit))?;
            has_digit = true;
        }
        has_digit.then_some(value)
    }

    fn catalog_plain_number(value: Option<&Value>) -> Option<u64> {
        match value? {
            Value::Number(number) => number.as_u64(),
            Value::String(text) => text.parse().ok(),
            _ => None,
        }
    }

    fn catalog_item(row: &mut Value, shop_id: u32, lifetime_balance: u64) -> Option<SrpgShopItem> {
        let cells = row.as_array_mut()?;
        let type_id = catalog_plain_number(cells.get(11))
            .and_then(|number| u8::try_from(number).ok())
            .unwrap_or(0);
        let kind = if type_id == 1 {
            SrpgShopItemKind::Song
        } else {
            SrpgShopItemKind::Relic
        };
        let cost = cells.get(7).and_then(catalog_number_with_commas);
        let censor = shop_id == 2 && cost.is_some_and(|cost| cost > lifetime_balance);
        let difficulty = (kind == SrpgShopItemKind::Song && !censor)
            .then(|| {
                catalog_plain_number(cells.get(12)).and_then(|number| u32::try_from(number).ok())
            })
            .flatten();
        let bpm = (kind == SrpgShopItemKind::Song && !censor)
            .then(|| {
                catalog_plain_number(cells.get(13)).and_then(|number| u32::try_from(number).ok())
            })
            .flatten();
        let mut cell = |index: usize| match cells.get_mut(index).map(Value::take) {
            Some(Value::String(text)) => text,
            value => value_text_ref(value.as_ref()).into_owned(),
        };
        let mut item_id = cell(0);
        item_id.shrink_to_fit();
        Some(SrpgShopItem {
            item_id,
            kind,
            name: if censor {
                "???".to_string()
            } else {
                clean_owned_cell(cell(2))
            },
            description: if censor {
                "Reach the required lifetime Jej total to reveal this song.".to_string()
            } else {
                clean_owned_cell(cell(3))
            },
            effect: if censor {
                "Difficulty: ???  •  Speed Tier: ???".to_string()
            } else {
                let effect = clean_owned_cell(cell(4));
                if effect.contains('|') {
                    effect.replace('|', "  •  ")
                } else {
                    effect
                }
            },
            cost,
            difficulty,
            bpm,
            type_id,
            owned: false,
            site_downloaded: false,
            downloaded: false,
            download_url: None,
        })
    }

    fn purchase_download_from_object(map: &Map<String, Value>) -> Option<PurchaseDownload> {
        let url = value_text_ref(Some(object_text_value(
            map,
            &["url", "href", "download_url"],
        )?));
        if !url.contains(".zip") {
            return None;
        }
        Some(PurchaseDownload {
            name: object_text_value(map, &["song", "title", "name"])
                .map(|name| clean_cell(value_text_ref(Some(name)).as_ref()).into_owned())
                .unwrap_or_else(|| "SRPG10 unlock".to_string()),
        })
    }

    fn object_array_mut<'a>(
        map: &'a mut Map<String, Value>,
        keys: &[&str],
    ) -> Option<&'a mut Vec<Value>> {
        let index = keys.iter().find_map(|wanted| {
            map.iter()
                .enumerate()
                .find(|(_, (key, _))| key.eq_ignore_ascii_case(wanted))
                .filter(|(_, (_, value))| value.is_array())
                .map(|(index, _)| index)
        })?;
        map.values_mut().nth(index)?.as_array_mut()
    }

    fn object_text_value<'a>(map: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
        keys.iter().find_map(|wanted| {
            map.iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(wanted))
                .map(|(_, value)| value)
                .filter(|value| match value {
                    Value::String(text) => !text.is_empty(),
                    Value::Number(_) | Value::Bool(_) => true,
                    _ => false,
                })
        })
    }

    fn value_text(value: &Value) -> String {
        value_text_ref(Some(value)).into_owned()
    }

    fn value_text_ref(value: Option<&Value>) -> Cow<'_, str> {
        match value {
            Some(Value::String(value)) => Cow::Borrowed(value),
            Some(Value::Number(value)) => Cow::Owned(value.to_string()),
            Some(Value::Bool(true)) => Cow::Borrowed("true"),
            Some(Value::Bool(false)) => Cow::Borrowed("false"),
            _ => Cow::Borrowed(""),
        }
    }

    fn clean_owned_cell(mut text: String) -> String {
        match clean_cell(&text) {
            Cow::Borrowed(clean) => {
                let len = clean.len();
                text.truncate(len);
                text.shrink_to_fit();
                text
            }
            Cow::Owned(clean) => clean,
        }
    }

    fn clean_cell(text: &str) -> Cow<'_, str> {
        let mut previous_space = true;
        let prefix_end = if text
            .as_bytes()
            .first()
            .is_some_and(|byte| matches!(byte, b'<' | b'>' | b'&'))
        {
            0
        } else {
            text.char_indices()
                .find_map(|(index, ch)| {
                    let needs_cleanup = matches!(ch, '<' | '>' | '&')
                        || (ch.is_whitespace() && (ch != ' ' || previous_space));
                    previous_space = ch == ' ';
                    needs_cleanup.then_some(index)
                })
                .unwrap_or(text.len())
        };
        // Delay a trailing space until the next visible character needs it.
        let prefix = text[..prefix_end]
            .strip_suffix(' ')
            .unwrap_or(&text[..prefix_end]);
        if prefix_end == text.len() {
            return Cow::Borrowed(prefix);
        }
        let mut out = String::with_capacity(text.len());
        out.push_str(prefix);
        let mut in_tag = false;
        let mut pending_space = prefix.len() < prefix_end;
        let mut rest = &text[prefix_end..];
        while !rest.is_empty() {
            // The legacy replacement order decodes these two nested forms because
            // `&amp;` is replaced before the later `&lt;`/`&gt;` passes.
            let (ch, consumed) = if rest.starts_with("&amp;lt;") {
                ('<', "&amp;lt;".len())
            } else if rest.starts_with("&amp;gt;") {
                ('>', "&amp;gt;".len())
            } else if rest.starts_with("&apos;") {
                ('\'', "&apos;".len())
            } else if rest.starts_with("&quot;") {
                ('"', "&quot;".len())
            } else if rest.starts_with("&amp;") {
                ('&', "&amp;".len())
            } else if rest.starts_with("&lt;") {
                ('<', "&lt;".len())
            } else if rest.starts_with("&gt;") {
                ('>', "&gt;".len())
            } else {
                let ch = rest.chars().next().expect("rest is non-empty");
                (ch, ch.len_utf8())
            };
            rest = &rest[consumed..];
            match ch {
                '<' => in_tag = true,
                '>' => {
                    in_tag = false;
                    pending_space = !out.is_empty();
                }
                _ if !in_tag && ch.is_whitespace() => pending_space = !out.is_empty(),
                _ if !in_tag => {
                    if pending_space {
                        out.push(' ');
                        pending_space = false;
                    }
                    out.push(ch);
                }
                _ => {}
            }
        }
        Cow::Owned(out)
    }

    fn absolutize_url(url: String) -> String {
        let mut url = if url.contains('\\') {
            let mut bytes = url.into_bytes();
            bytes.dedup_by(|current, previous| {
                if *current == b'/' && *previous == b'\\' {
                    *previous = b'/';
                    true
                } else {
                    false
                }
            });
            String::from_utf8(bytes).expect("removing ASCII backslashes preserves UTF-8")
        } else {
            url
        };
        if url.starts_with("https://") || url.starts_with("http://") {
            url.shrink_to_fit();
            url
        } else if url.starts_with('/') {
            format!("{BASE_ORIGIN}{url}")
        } else {
            format!("{BASE_ORIGIN}/{}", url.trim_start_matches("./"))
        }
    }
}

fn mutations(text: &str, mut compare: impl FnMut(&str)) {
    for end in 0..=text.len() {
        if text.is_char_boundary(end) {
            compare(&text[..end]);
        }
    }
    for (i, ch) in text.char_indices() {
        for replacement in [' ', '\\', '\n', ']', '}', '"', '0', ':'] {
            let mut changed = text.to_owned();
            changed.replace_range(i..i + ch.len_utf8(), &replacement.to_string());
            compare(&changed);
        }
    }
}

#[test]
fn catalog_projection_sorting_and_aliases() {
    let compare = |text: &str| {
        for (shop, balance) in [(0, 0), (2, 1000), (2, u64::MAX)] {
            assert_eq!(
                old::parse_catalog(text, shop, balance),
                native::parse_catalog(text, shop, balance),
                "{text:?}, shop {shop}, balance {balance}"
            );
        }
    };
    let small = r#"{"data":[["7","chart.png","Fast Song","Purchase to unlock","Difficulty: 14|Speed Tier: 180 BPM","2","0","1234","0","0","0","1","14","180","0"],["2","axe.png","Stone Axe","Useful","Lv. 1 EP","0","0","294","0","0","0","0","---","---","---"]]}"#;
    let mut mixed = vec![
        serde_json::json!([]),
        serde_json::json!(null),
        serde_json::json!({}),
        serde_json::json!(5),
    ];
    for i in 0..200 {
        let cost = if i % 4 == 0 {
            serde_json::json!(format!("+,{}", 1000 + i))
        } else if i % 7 == 0 {
            serde_json::json!(i as f64 + 0.5)
        } else {
            serde_json::json!(i)
        };
        mixed.push(serde_json::json!([
            match i%5 {0=>serde_json::json!(i),1=>serde_json::json!(true),2=>serde_json::json!(["id"]),3=>serde_json::json!(-1.5),_=>serde_json::json!(i.to_string())},
            {"unused":[1,2]},
            format!("  <b>Song {i}</b>&amp;lt;skip&amp;gt; &#x20; \u{1f98a}"),
            "description\r\n &quot;quote&quot;",
            "Difficulty: 15|Speed Tier: 200 BPM",
            null,
            false,
            cost,
            i%2,
            "0",
            "0",
            if i%7==0 {"0"}else{"1"},
            if i%3==0 {"1,4"}else{"14"},
            "175",
            {"tail":[true,false,1.25]}
        ]));
    }
    compare(
        &serde_json::json!({"DATA":mixed,"data":[["later"]],"rows":[["fallback"]]}).to_string(),
    );
    compare(&serde_json::to_string(&mixed).unwrap());
    for text in [
        small,
        "[]",
        "{}",
        "false",
        "null",
        "3",
        r#""string""#,
        r#"{"data":[],"aaData":[["wrong"]]}"#,
        r#"{"DATA":null,"data":[["wrong"]],"aaData":[["fallback"]]}"#,
        r#"{"data":[["old"]],"data":[["new"]]}"#,
        r#"{"data":[["old"]],"data":false,"ROWS":[["fallback"]]}"#,
        r#"{"Data":[["second"]],"DATA":[["first"]]}"#,
        r#"{"\u0044ATA":[["escaped"]],"DATA":[["last"]]}"#,
        r#"{"items":[1,true,{},[],[null],["same"],["other"]]}"#,
        r#"{"data":[["a",0,"a","b","c",0,0,"18446744073709551615","0",0,0,1,4294967296,18446744073709551615],["b",0,"b","c","d",0,0,"18446744073709551616","0",0,0,256,"+1","--"]]}"#,
        r#"{"data":[["id",1e9999]]}"#,
        r#"{"data":[],"unused":"\ud800"}"#,
        r#"{"ignored":1e9999,"data":[]}"#,
        r#"{"data":[["x"],["y"],["z"]]}"#,
    ] {
        compare(text);
        mutations(text, compare);
    }
    for count in [125, 126, 127, 128, 200] {
        let text = format!(
            r#"{{"data":[],"unused":{}0{}}}"#,
            "[".repeat(count),
            "]".repeat(count)
        );
        compare(&text);
    }
}

#[test]
fn downloads_typed_schema_and_coercion() {
    let compare = |text: &str| {
        assert_eq!(
            old::parse_downloads(text),
            native::parse_downloads(text),
            "{text:?}"
        )
    };
    let fixture = r#"{"unlocks":[{"id":7,"data":"Difficulty: 14|Speed Tier: 180 BPM","song":"<b>Fast Song</b> &amp; more","url":"\/downloads\/unlocks\/7.zip","dled":1},{"id":"8","song":"Other","url":"./downloads/8.zip"},{"id":true,"song":"Not ZIP","url":"preview.jpg"}],"errors":[]}"#;
    for text in [
        fixture,
        "{}",
        "[]",
        "null",
        "false",
        r#"{"unlocks":[],"errors":[]}"#,
        r#"{"errors":["Not enough Gold","Try later"]}"#,
        r#"{"unlocks":[{"id":true,"data":" \t x","song":" \u00e9\uD83D\uDE00 ","url":"a\\/b.zip","dled":255}]}"#,
        r#"{"unlocks":[{"id":["nested",{"x":true}],"song":"Song","url":"https://example.invalid/1.zip"},{"id":-0.0,"song":"Song","url":"http://example.invalid/2.zip"},{"id":-18446744073709551616,"song":"Song","url":"/3.zip"}]}"#,
        r#"{"unlocks":[{"id":1.00000000000000011102230246251565404236316680908203125,"song":"Song","url":"x.zip"}]}"#,
        r#"{"unlocks":[{"id":{"a":1,"a":2},"data":"","song":"x","url":"x.zip"}]}"#,
        r#"{"unlocks":[{"song":"x","url":"x.zip"}]}"#,
        r#"{"unlocks":[{"id":null,"song":"x","url":"x.zip","dled":256}]}"#,
        r#"{"unlocks":[{"id":0,"song":"x","url":"x.zip","dled":-1}]}"#,
        r#"{"unlocks":[{"id":0,"song":"x","url":"x.zip","dled":"1"}]}"#,
        r#"{"unlocks":[{"id":0,"id":1,"song":"x","url":"x.zip"}]}"#,
        r#"{"unlocks":[],"unlocks":[]}"#,
        r#"{"unlocks":[{"id":0,"song":null,"url":"x.zip"}],"errors":["error"]}"#,
        r#"{"errors":[false]}"#,
        r#"{"unlocks":[{"id":0,"song":"x","url":"x.zip","ignored":"\ud800","unknown":1e9999}]}"#,
        r#"{"unlocks":[{"id":"\ud800","song":"x","url":"x.zip"}]}"#,
        r#"[[[7,"details","x","x.zip",1]],[]]"#,
        r#"[[[7,"details","x","x.zip"]],[]]"#,
        r#"[[[7,"details","x","x.zip",1,0]],[]]"#,
    ] {
        compare(text);
        mutations(text, compare);
    }
    for depth in [125, 126, 127, 128, 200] {
        let text = format!(
            r#"{{"unlocks":[{{"id":{}0{},"song":"x","url":"x.zip"}}]}}"#,
            "[".repeat(depth),
            "]".repeat(depth)
        );
        compare(&text);
    }
}
#[test]
fn purchase_alias_selection_and_strict_dynamic_validation() {
    let compare = |text: &str| {
        assert_eq!(
            old::parse_purchase(text),
            native::parse_purchase(text),
            "{text:?}"
        )
    };
    for text in [
        r#"{"unlocks":{"song":"Fast Song","url":"\/downloads\/unlocks\/7.zip"},"errors":[]}"#,
        r#"{"errors":["Not enough Gold"]}"#,
        r#"{"errors":[true,false,1,null,{},[],"error ", "second"]}"#,
        r#"{"errors":"not a list","unlocks":[]}"#,
        r#"{"unlocks":{"URL":"/good.zip","url":"/bad.png","TITLE":"<b>Song</b> &amp; title"}}"#,
        r#"{"unlocks":{"URL":null,"url":"/ignored.zip","href":"/fallback.zip","SONG":false,"name":"ignored"}}"#,
        r#"{"unlocks":{"url":"/good.zip","song":"","Song":[],"title":"<i>fallback</i>"}}"#,
        r#"{"unlocks":{"url":"/good.zip","song":1.23}}"#,
        r#"{"unlocks":{"url":"/good.zip","song":false}}"#,
        r#"{"unlocks":{"url":"/good.zip","song":"\u00e9\ud83d\ude00"}}"#,
        r#"{"unlocks":{"url":"/good.zip"}}"#,
        r#"{"unlocks":{"url":"x.ZIP","description":"x"}}"#,
        r#"{"unlocks":{"url":"first.zip"},"unlocks":{"url":"second.png"}}"#,
        r#"{"errors":["first"],"errors":[]}"#,
        r#"{"errors":[],"other":"\ud800"}"#,
        r#"{"unlocks":{"ignored":1e9999,"url":"x.zip"}}"#,
        "{}",
        "[]",
        "3",
        "false",
        "null",
        r#""str""#,
    ] {
        compare(text);
        mutations(text, compare);
    }
    for depth in [125, 126, 127, 128, 200] {
        compare(&format!(
            r#"{{"errors":[],"extra":{}0{}}}"#,
            "[".repeat(depth),
            "]".repeat(depth)
        ));
    }
}

#[test]
fn production_shop_uses_native_json() {
    let transport = include_str!("../../../crates/deadsync-online/src/srpg_shop.rs");
    let wire = include_str!("../../../crates/deadsync-online/src/srpg_shop/wire.rs");
    for src in [transport, wire] {
        for line in src.lines().take_while(|line| *line != "mod tests {") {
            assert!(!line.contains("serde_json::"));
            assert!(!line.contains("serde::"));
        }
    }
}
