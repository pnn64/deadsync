use deadlib_serialize::json::{self, Decode, DecodeResult, Reader, Value};

const MEDIA_BASE: &str = "https://stepmaniaonline.net";

/// The columns of the rendered table, in the order the endpoint emits them.
/// Named rather than numbered at the use site, because a silent column shift is
/// the most likely way this breaks.
pub(super) mod column {
    pub const BANNER: usize = 0;
    pub const NAME: usize = 1;
    pub const DATE: usize = 5;
    pub const TYPES: usize = 4;
    pub const COUNT: usize = 7;
}

/// What the detail endpoint knows that the CSV does not.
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

/// Project only the four interesting cells out of each rendered HTML row.
/// Duplicate data keys keep the last value, as the previous Value tree did.
struct DetailsPage(Option<Vec<(u64, PackDetails)>>);

impl<'de> Decode<'de> for DetailsPage {
    fn decode<const UTF8: bool>(reader: &mut Reader<'de, UTF8>) -> DecodeResult<Self> {
        if !reader.is_object() {
            reader.skip_checked()?;
            return Ok(Self(None));
        }
        reader.object("a map", |object| {
            let mut data = None;
            while let Some(key) = object.next_key()? {
                if key == "data" {
                    data = object.value_with(read_rows)?;
                } else {
                    object.value_with(|reader| reader.skip_checked())?;
                }
            }
            Ok(Self(data))
        })
    }
}

fn read_rows<const UTF8: bool>(
    reader: &mut Reader<'_, UTF8>,
) -> DecodeResult<Option<Vec<(u64, PackDetails)>>> {
    if !reader.is_sequence() {
        reader.skip_checked()?;
        return Ok(None);
    }
    reader.sequence("a sequence", |rows| {
        let mut out = Vec::new();
        while let Some(row) = rows.next_element_with(read_row)? {
            if let Some(row) = row {
                out.push(row);
            }
        }
        Ok(Some(out))
    })
}

fn read_row<const UTF8: bool>(
    reader: &mut Reader<'_, UTF8>,
) -> DecodeResult<Option<(u64, PackDetails)>> {
    if !reader.is_sequence() {
        reader.skip_checked()?;
        return Ok(None);
    }
    reader.sequence("a sequence", |cells| {
        let mut id = None;
        let mut details = PackDetails::default();
        let mut index = 0;
        while let Some(()) = cells.next_element_with(|reader| {
            match index {
                column::BANNER => details.banner_url = reader.project_string(banner_url)?.flatten(),
                column::NAME => id = reader.project_string(pack_id)?.flatten(),
                column::TYPES => {
                    details.chart_types = reader.project_string(chart_types)?.unwrap_or_default()
                }
                column::DATE => details.date_added = reader.project_string(date_added)?.flatten(),
                _ => reader.skip_checked()?,
            }
            index += 1;
            Ok(())
        })? {}
        Ok(if index >= column::COUNT {
            id.map(|id| (id, details))
        } else {
            None
        })
    })
}

fn date_added(cell: &str) -> Option<String> {
    inner_text(cell)
        .filter(|value| is_iso_date(value))
        .map(str::to_owned)
}

/// Pull the rows out of one datatables response.
///
/// Deliberately hand-written rather than a JSON derive: `data` is an array of
/// arrays of HTML strings, and every field wanted from it is an attribute or a
/// text node inside that HTML.
pub(crate) fn parse_page(body: &str) -> Result<Vec<(u64, PackDetails)>, String> {
    match json::decode_str::<DetailsPage>(body) {
        Ok(DetailsPage(data)) => {
            data.ok_or_else(|| "details response has no data array".to_owned())
        }
        // Keep exact dynamic-value parse diagnostics on malformed input.
        Err(_) => parse_page_value(body),
    }
}

#[cold]
fn parse_page_value(body: &str) -> Result<Vec<(u64, PackDetails)>, String> {
    let value: Value =
        json::from_str(body).map_err(|error| format!("details response: {error}"))?;
    let rows = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "details response has no data array".to_owned())?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(cells) = row.as_array() else {
            continue;
        };
        if cells.len() < column::COUNT {
            continue;
        }
        let cell = |index: usize| cells.get(index).and_then(Value::as_str);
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

/// `<a ... href="/pack/5262">Name</a>` -> 5262
fn pack_id(cell: &str) -> Option<u64> {
    let start = cell.find("/pack/")? + "/pack/".len();
    let rest = &cell[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// `<img ... data-src="/media/images/packs/<hash>.jpg">` -> absolute URL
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

/// `data-sort="[&#x27;dance&#x27;, &#x27;pump&#x27;]"` -> ["dance", "pump"]
///
/// The attribute is a Python list literal that has been HTML-escaped, so the
/// quotes arrive as entities. Reading the `alt` attributes of the type icons
/// instead would be prettier and is not reliable: a pack with many types only
/// renders the first few.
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

/// The value of one attribute, without pulling in an HTML parser for what is
/// always a single well-formed tag written by the same template.
fn attribute<'a>(cell: &'a str, prefix: &str) -> Option<&'a str> {
    let start = cell.find(prefix)? + prefix.len();
    let rest = &cell[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// The text between the first `>` and the following `<`.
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

/// Just enough entity decoding for the attributes this endpoint emits.
fn decode_entities(raw: &str) -> String {
    raw.replace("&#x27;", "'")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}
