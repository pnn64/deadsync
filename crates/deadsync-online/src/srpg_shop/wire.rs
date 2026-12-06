//! Native SRPG shop wire schemas and response projections.

use super::{
    BASE_ORIGIN, ParsedDownload, PurchaseDownload, PurchaseResult, SrpgShopError, SrpgShopItem,
    SrpgShopItemKind,
};
use deadlib_serialize::{
    json::{self, Decode, DecodeResult, Number, Reader, Value},
    json_decode_struct,
};
use std::borrow::Cow;

/// Dynamic cells have historically been coercible only when scalar. Borrow
/// strings and validate discarded composite cells as dynamic JSON, not as
/// loosely ignored typed fields.
#[derive(Default)]
enum Cell<'a> {
    Text(Cow<'a, str>),
    Number(Number),
    Bool(bool),
    #[default]
    Other,
}

impl<'a> Decode<'a> for Cell<'a> {
    #[inline]
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        if reader.is_string() {
            return Ok(Self::Text(reader.string()?));
        }
        if reader.is_object() || reader.is_sequence() {
            reader.skip_checked()?;
            return Ok(Self::Other);
        }
        Ok(match reader.read::<Value>()? {
            Value::Number(number) => Self::Number(number),
            Value::Bool(value) => Self::Bool(value),
            _ => Self::Other,
        })
    }
}

impl Cell<'_> {
    fn into_text(self) -> String {
        match self {
            Self::Text(text) => text.into_owned(),
            Self::Number(number) => number.to_string(),
            Self::Bool(value) => value.to_string(),
            Self::Other => String::new(),
        }
    }

    fn into_cleaned(self) -> String {
        match self {
            Self::Text(text) => clean_cow_cell(text),
            other => other.into_text(),
        }
    }

    fn has_text(&self) -> bool {
        match self {
            Self::Text(text) => !text.is_empty(),
            Self::Number(_) | Self::Bool(_) => true,
            Self::Other => false,
        }
    }

    /// Sort columns accept commas; the displayed type, difficulty and BPM
    /// have always used the stricter plain unsigned spelling.
    fn numbers(&self) -> (Option<u64>, Option<u64>) {
        match self {
            Self::Number(number) => {
                let n = number.as_u64();
                (n, n)
            }
            Self::Text(text) if text.contains(',') => (parse_u64_ignoring_commas(text), None),
            Self::Text(text) => {
                let n = text.parse().ok();
                (n, n)
            }
            _ => (None, None),
        }
    }
}

fn borrow_text<'a, const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Cow<'a, str>> {
    reader.string()
}

struct DownloadResponse<'a> {
    unlocks: Vec<DownloadRow<'a>>,
    errors: Vec<String>,
}

json_decode_struct!(impl<'de> DownloadResponse<'de>, "DownloadResponse", {
    unlocks: default => "unlocks",
    errors: default => "errors",
});

struct DownloadRow<'a> {
    id: Cell<'a>,
    data: Cow<'a, str>,
    song: Cow<'a, str>,
    url: Cow<'a, str>,
    dled: u8,
}

json_decode_struct!(impl<'de> DownloadRow<'de>, "DownloadRow", {
    id: required => "id",
    data: default => "data" with borrow_text,
    song: required => "song" with borrow_text,
    url: required => "url" with borrow_text,
    dled: default => "dled",
});

pub(super) fn parse_downloads(body: &str) -> Result<Vec<ParsedDownload>, SrpgShopError> {
    let response: DownloadResponse<'_> = json::decode_str(body)
        .map_err(|error| SrpgShopError::InvalidResponse(error.to_string()))?;
    if !response.errors.is_empty() {
        return Err(SrpgShopError::InvalidResponse(response.errors.join(" ")));
    }
    Ok(response
        .unlocks
        .into_iter()
        .filter(|row| row.url.contains(".zip"))
        .map(|row| {
            let mut item_id = row.id.into_text();
            item_id.shrink_to_fit();
            ParsedDownload {
                item_id,
                name: clean_cow_cell(row.song),
                details: clean_cow_cell(row.data),
                url: absolutize_url(row.url),
                site_downloaded: row.dled != 0,
            }
        })
        .collect())
}

type SortKey = [u64; 5];

struct CatalogRow<'a> {
    key: SortKey,
    id: Cell<'a>,
    name: Cell<'a>,
    description: Cell<'a>,
    effect: Cell<'a>,
    cost: Option<u64>,
    difficulty: Option<u32>,
    bpm: Option<u32>,
    type_id: u8,
}

impl Default for CatalogRow<'_> {
    fn default() -> Self {
        Self {
            key: [u64::MAX; 5],
            id: Cell::Other,
            name: Cell::Other,
            description: Cell::Other,
            effect: Cell::Other,
            cost: None,
            difficulty: None,
            bpm: None,
            type_id: 0,
        }
    }
}

impl CatalogRow<'_> {
    fn item(&mut self, shop_id: u32, lifetime_balance: u64) -> SrpgShopItem {
        let kind = if self.type_id == 1 {
            SrpgShopItemKind::Song
        } else {
            SrpgShopItemKind::Relic
        };
        let censor = shop_id == 2 && self.cost.is_some_and(|cost| cost > lifetime_balance);
        let visible_song = kind == SrpgShopItemKind::Song && !censor;
        let mut item_id = std::mem::take(&mut self.id).into_text();
        item_id.shrink_to_fit();
        SrpgShopItem {
            item_id,
            kind,
            name: if censor {
                "???".to_string()
            } else {
                std::mem::take(&mut self.name).into_cleaned()
            },
            description: if censor {
                "Reach the required lifetime Jej total to reveal this song.".to_string()
            } else {
                std::mem::take(&mut self.description).into_cleaned()
            },
            effect: if censor {
                "Difficulty: ???  \u{2022}  Speed Tier: ???".to_string()
            } else {
                let effect = std::mem::take(&mut self.effect).into_cleaned();
                if effect.contains('|') {
                    effect.replace('|', "  \u{2022}  ")
                } else {
                    effect
                }
            },
            cost: self.cost,
            difficulty: if visible_song { self.difficulty } else { None },
            bpm: if visible_song { self.bpm } else { None },
            type_id: self.type_id,
            owned: false,
            site_downloaded: false,
            downloaded: false,
            download_url: None,
        }
    }
}

fn read_catalog_row<'a, const UTF8: bool>(
    reader: &mut Reader<'a, UTF8>,
) -> DecodeResult<Option<CatalogRow<'a>>> {
    if !reader.is_sequence() {
        reader.skip_checked()?;
        return Ok(None);
    }
    reader.sequence("a sequence", |cells| {
        let mut row = CatalogRow::default();
        let mut index = 0;
        while let Some(()) = cells.next_element_with(|reader| {
            match index {
                0 => row.id = reader.read()?,
                2 => row.name = reader.read()?,
                3 => row.description = reader.read()?,
                4 => row.effect = reader.read()?,
                7 => {
                    row.cost = reader.read::<Cell>()?.numbers().0;
                    row.key[4] = row.cost.unwrap_or(u64::MAX);
                }
                8 => row.key[1] = reader.read::<Cell>()?.numbers().0.unwrap_or(u64::MAX),
                11 => {
                    let (sort, plain) = reader.read::<Cell>()?.numbers();
                    row.key[0] = sort.unwrap_or(u64::MAX);
                    row.type_id = plain.and_then(|n| u8::try_from(n).ok()).unwrap_or(0);
                }
                12 => {
                    let (sort, plain) = reader.read::<Cell>()?.numbers();
                    row.key[2] = sort.unwrap_or(u64::MAX);
                    row.difficulty = plain.and_then(|n| u32::try_from(n).ok());
                }
                13 => {
                    let (sort, plain) = reader.read::<Cell>()?.numbers();
                    row.key[3] = sort.unwrap_or(u64::MAX);
                    row.bpm = plain.and_then(|n| u32::try_from(n).ok());
                }
                _ => reader.skip_checked()?,
            }
            index += 1;
            Ok(())
        })? {}
        Ok(Some(row))
    })
}

fn read_catalog_rows<'a, const UTF8: bool>(
    reader: &mut Reader<'a, UTF8>,
) -> DecodeResult<Option<Vec<CatalogRow<'a>>>> {
    if !reader.is_sequence() {
        reader.skip_checked()?;
        return Ok(None);
    }
    let capacity = (reader.remaining_len() / 180).min(2048);
    reader.sequence("a sequence", |array| {
        let mut rows = Vec::with_capacity(capacity);
        while let Some(row) = array.next_element_with(read_catalog_row)? {
            if let Some(row) = row {
                rows.push(row);
            }
        }
        Ok(Some(rows))
    })
}

// The old dynamic map was sorted by exact key. For each case-insensitive
// alias, only its lexically first spelling participates, even when that
// spelling's value has the wrong type. Duplicate exact keys are last-wins.
type Alias<'a, T> = Option<(Cow<'a, str>, T)>;

fn preferred<T>(slot: &Alias<'_, T>, key: &str) -> bool {
    slot.as_ref().is_none_or(|(prior, _)| key <= prior.as_ref())
}

struct Catalog<'a>(Option<Vec<CatalogRow<'a>>>);

impl<'a> Decode<'a> for Catalog<'a> {
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        if !reader.is_object() {
            return read_catalog_rows(reader).map(Self);
        }
        reader.object("a map", |object| {
            let mut choices: [Alias<'a, Option<Vec<CatalogRow<'a>>>>; 4] =
                std::array::from_fn(|_| None);
            const ALIASES: [&str; 4] = ["data", "aaData", "rows", "items"];
            while let Some(key) = object.next_key()? {
                if let Some(index) = ALIASES
                    .iter()
                    .position(|name| key.eq_ignore_ascii_case(name))
                    && preferred(&choices[index], &key)
                {
                    choices[index] = Some((key, object.value_with(read_catalog_rows)?));
                } else {
                    object.value_with(|reader| reader.skip_checked())?;
                }
            }
            Ok(Self(
                choices.into_iter().flatten().find_map(|(_, rows)| rows),
            ))
        })
    }
}

pub(super) fn parse_catalog(
    body: &str,
    shop_id: u32,
    lifetime_balance: u64,
) -> Result<Vec<SrpgShopItem>, SrpgShopError> {
    let Catalog(rows) = json::decode_str(body)
        .map_err(|error| SrpgShopError::InvalidResponse(error.to_string()))?;
    let mut rows = rows
        .ok_or_else(|| SrpgShopError::InvalidResponse("SRPG10 catalog has no rows".to_string()))?;
    let mut keyed = Vec::with_capacity(rows.len());
    keyed.extend(rows.iter_mut().map(|row| (row.key, row)));
    keyed.sort_by_key(|(key, _)| *key);
    Ok(keyed
        .into_iter()
        .map(|(_, row)| row.item(shop_id, lifetime_balance))
        .collect())
}

fn read_purchase_errors<const UTF8: bool>(
    reader: &mut Reader<'_, UTF8>,
) -> DecodeResult<Vec<String>> {
    if !reader.is_sequence() {
        reader.skip_checked()?;
        return Ok(Vec::new());
    }
    reader.sequence("a sequence", |array| {
        let mut errors = Vec::new();
        while let Some(text) =
            array.next_element_with(|reader| reader.project_string(str::to_owned))?
        {
            if let Some(text) = text {
                errors.push(text);
            }
        }
        Ok(errors)
    })
}

fn read_purchase_unlock<'a, const UTF8: bool>(
    reader: &mut Reader<'a, UTF8>,
) -> DecodeResult<Option<PurchaseDownload>> {
    if !reader.is_object() {
        reader.skip_checked()?;
        return Ok(None);
    }
    reader.object("a map", |object| {
        const ALIASES: [&str; 6] = ["url", "href", "download_url", "song", "title", "name"];
        let mut chosen: [Alias<'a, Cell<'a>>; 6] = std::array::from_fn(|_| None);
        while let Some(key) = object.next_key()? {
            if let Some(index) = ALIASES
                .iter()
                .position(|name| key.eq_ignore_ascii_case(name))
                && preferred(&chosen[index], &key)
            {
                chosen[index] = Some((key, object.value()?));
            } else {
                object.value_with(|reader| reader.skip_checked())?;
            }
        }
        let [url, href, download_url, song, title, name] = chosen;
        let url = [url, href, download_url]
            .into_iter()
            .flatten()
            .map(|(_, cell)| cell)
            .find(Cell::has_text);
        if !matches!(url, Some(Cell::Text(text)) if text.contains(".zip")) {
            return Ok(None);
        }
        let name = [song, title, name]
            .into_iter()
            .flatten()
            .map(|(_, cell)| cell)
            .find(Cell::has_text)
            .map(Cell::into_cleaned)
            .unwrap_or_else(|| "SRPG10 unlock".to_string());
        Ok(Some(PurchaseDownload { name }))
    })
}

impl<'a> Decode<'a> for PurchaseResult {
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        let mut result = Self {
            errors: Vec::new(),
            download: None,
        };
        if !reader.is_object() {
            reader.skip_checked()?;
            return Ok(result);
        }
        reader.object("a map", |object| {
            while let Some(key) = object.next_key()? {
                match key.as_ref() {
                    "errors" => result.errors = object.value_with(read_purchase_errors)?,
                    "unlocks" => result.download = object.value_with(read_purchase_unlock)?,
                    _ => object.value_with(|reader| reader.skip_checked())?,
                }
            }
            Ok(result)
        })
    }
}

pub(super) fn parse_purchase(body: &str) -> Result<PurchaseResult, SrpgShopError> {
    json::decode_str(body).map_err(|error| SrpgShopError::InvalidResponse(error.to_string()))
}

fn clean_cow_cell(text: Cow<'_, str>) -> String {
    match text {
        Cow::Borrowed(text) => clean_cell(text).into_owned(),
        Cow::Owned(text) => clean_owned_cell(text),
    }
}

#[cfg(test)]
pub(super) fn catalog_number_with_commas(text: &str) -> Option<u64> {
    Cell::Text(Cow::Borrowed(text)).numbers().0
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

fn absolutize_url(url: Cow<'_, str>) -> String {
    let mut url = if url.contains('\\') {
        let mut bytes = url.into_owned().into_bytes();
        bytes.dedup_by(|current, previous| {
            if *current == b'/' && *previous == b'\\' {
                *previous = b'/';
                true
            } else {
                false
            }
        });
        Cow::Owned(String::from_utf8(bytes).expect("removing ASCII backslashes preserves UTF-8"))
    } else {
        url
    };
    if url.starts_with("https://") || url.starts_with("http://") {
        if let Cow::Owned(text) = &mut url {
            text.shrink_to_fit();
        }
        url.into_owned()
    } else if url.starts_with('/') {
        format!("{BASE_ORIGIN}{url}")
    } else {
        format!("{BASE_ORIGIN}/{}", url.trim_start_matches("./"))
    }
}
