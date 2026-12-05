//! XML readers for profile documents and legacy actor declarations. Each
//! reader preserves its format's text, entity, and error-handling contract;
//! neither resolves external entities or provides general-purpose XML validation.

use std::borrow::Cow;

mod actor;
pub use actor::{AttributeNode, parse_attribute_tree};

/// A parsed XML element node.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XmlNode {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Self>,
    /// Concatenated direct text content (whitespace-trimmed at the edges).
    pub text: String,
}

impl XmlNode {
    /// Returns the value of an attribute by name, if present.
    #[must_use]
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Returns the first direct child element with the given tag.
    #[must_use]
    pub fn child(&self, tag: &str) -> Option<&Self> {
        self.children.iter().find(|c| c.tag == tag)
    }

    /// Iterates direct child elements with the given tag.
    pub fn children_named<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Self> + 'a {
        self.children.iter().filter(move |c| c.tag == tag)
    }

    /// Trimmed text of the first direct child with the given tag, or `""`.
    #[must_use]
    pub fn child_text(&self, tag: &str) -> &str {
        self.child(tag).map(|c| c.text.as_str()).unwrap_or("")
    }

    /// Parses the text of a direct child into `T`, returning `None` when the
    /// child is absent, empty, or fails to parse.
    #[must_use]
    pub fn child_parse<T: std::str::FromStr>(&self, tag: &str) -> Option<T> {
        let t = self.child_text(tag).trim();
        if t.is_empty() {
            None
        } else {
            t.parse::<T>().ok()
        }
    }
}

#[derive(Debug)]
pub enum XmlError {
    Unterminated(&'static str),
    Malformed(&'static str),
    NoRoot,
}

impl std::fmt::Display for XmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unterminated(what) => write!(f, "unterminated {what}"),
            Self::Malformed(what) => write!(f, "malformed {what}"),
            Self::NoRoot => write!(f, "no root element"),
        }
    }
}

impl std::error::Error for XmlError {}

/// Parses an XML document and returns its single root element.
pub fn parse(input: &str) -> Result<XmlNode, XmlError> {
    let mut p = Parser { input, i: 0 };
    p.skip_prolog()?;
    let root = p.parse_element()?;
    Ok(root)
}

struct Parser<'a> {
    // ASCII XML delimiters bound spans in this already-validated UTF-8 input.
    input: &'a str,
    i: usize,
}

impl<'a> Parser<'a> {
    #[inline]
    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.i).copied()
    }

    #[inline]
    fn starts_with(&self, s: &str) -> bool {
        self.input.as_bytes()[self.i..].starts_with(s.as_bytes())
    }

    #[inline]
    fn skip_ws(&mut self) {
        let bytes = &self.input.as_bytes()[self.i..];
        self.i += bytes.len() - bytes.trim_ascii_start().len();
    }

    /// Skips XML declaration, comments, processing instructions, DOCTYPE and
    /// surrounding whitespace until the first real element start tag.
    fn skip_prolog(&mut self) -> Result<(), XmlError> {
        loop {
            self.skip_ws();
            if self.starts_with("<?") {
                self.skip_until("?>", "processing instruction")?;
            } else if self.starts_with("<!--") {
                self.skip_until("-->", "comment")?;
            } else if self.starts_with("<!") {
                // DOCTYPE or similar: skip to the next '>'.
                self.skip_until(">", "declaration")?;
            } else {
                return Ok(());
            }
        }
    }

    fn skip_until(&mut self, end: &str, what: &'static str) -> Result<(), XmlError> {
        if let Some(pos) = self.input[self.i..].find(end) {
            self.i += pos + end.len();
            Ok(())
        } else {
            Err(XmlError::Unterminated(what))
        }
    }

    /// Parses one element starting at a `<` that introduces a normal tag.
    fn parse_element(&mut self) -> Result<XmlNode, XmlError> {
        if self.peek() != Some(b'<') {
            return Err(XmlError::NoRoot);
        }
        self.i += 1; // consume '<'

        let tag = self.read_name();
        if tag.is_empty() {
            return Err(XmlError::Malformed("tag name"));
        }
        let mut node = XmlNode {
            tag,
            ..Default::default()
        };

        // Attributes.
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'/') => {
                    // Self-closing.
                    self.i += 1;
                    if self.peek() == Some(b'>') {
                        self.i += 1;
                        return Ok(node);
                    }
                    return Err(XmlError::Malformed("self-closing tag"));
                }
                Some(b'>') => {
                    self.i += 1;
                    break;
                }
                Some(_) => {
                    let name = self.read_name();
                    if name.is_empty() {
                        return Err(XmlError::Malformed("attribute name"));
                    }
                    self.skip_ws();
                    if self.peek() != Some(b'=') {
                        // Valueless attribute; record empty and continue.
                        node.attrs.push((name, String::new()));
                        continue;
                    }
                    self.i += 1; // '='
                    self.skip_ws();
                    let value = self.read_attr_value()?;
                    node.attrs.push((name, value));
                }
                None => return Err(XmlError::Unterminated("start tag")),
            }
        }

        // Content until matching end tag.
        let mut text = Cow::Borrowed("");
        loop {
            match self.peek() {
                None => return Err(XmlError::Unterminated("element")),
                Some(b'<') => {
                    if self.starts_with("</") {
                        self.close_element()?;
                        node.text = match text {
                            Cow::Borrowed(text) => trim_text_end(text).to_owned(),
                            Cow::Owned(mut text) => {
                                trim_string_in_place(&mut text);
                                text
                            }
                        };
                        return Ok(node);
                    } else if self.starts_with("<!--") {
                        self.skip_until("-->", "comment")?;
                    } else if self.starts_with("<![CDATA[") {
                        self.i += "<![CDATA[".len();
                        let start = self.i;
                        if let Some(pos) = self.input[self.i..].find("]]>") {
                            append_text(&mut text, &self.input[start..start + pos]);
                            self.i += pos + 3;
                        } else {
                            return Err(XmlError::Unterminated("CDATA"));
                        }
                    } else {
                        let child = self.parse_element()?;
                        node.children.push(child);
                    }
                }
                Some(_) => {
                    // Text run up to the next '<'.
                    let start = self.i;
                    self.i += self.input[start..]
                        .find('<')
                        .unwrap_or(self.input.len() - start);
                    let run = &self.input[start..self.i];
                    let has_entities = run.contains('&');
                    // A leaf or an indentation-only parent commonly has a
                    // single direct text run immediately before the close. In
                    // that case no Cow state or second content iteration is
                    // necessary.
                    if text.is_empty() && self.starts_with("</") {
                        self.close_element()?;
                        node.text = if has_entities {
                            let mut decoded = String::with_capacity(run.len());
                            append_decoded_entities(&mut decoded, run);
                            trim_string_in_place(&mut decoded);
                            decoded
                        } else {
                            trim_text_end(trim_text_start(run)).to_owned()
                        };
                        return Ok(node);
                    }
                    if has_entities {
                        let mut decoded = match text {
                            Cow::Borrowed(prefix) => {
                                let mut joined = String::with_capacity(prefix.len() + run.len());
                                joined.push_str(prefix);
                                joined
                            }
                            Cow::Owned(text) => text,
                        };
                        append_decoded_entities(&mut decoded, run);
                        text = Cow::Owned(decoded);
                    } else {
                        append_text(&mut text, run);
                    }
                }
            }
        }
    }

    #[inline]
    fn close_element(&mut self) -> Result<(), XmlError> {
        self.i += 2;
        self.skip_name();
        self.skip_ws();
        if self.peek() != Some(b'>') {
            return Err(XmlError::Malformed("end tag"));
        }
        self.i += 1;
        Ok(())
    }

    fn read_name(&mut self) -> String {
        let start = self.i;
        self.skip_name();
        self.input[start..self.i].to_owned()
    }

    #[inline]
    fn skip_name(&mut self) {
        let bytes = &self.input.as_bytes()[self.i..];
        self.i += bytes
            .iter()
            .position(|&c| c.is_ascii_whitespace() || matches!(c, b'>' | b'/' | b'='))
            .unwrap_or(bytes.len());
    }

    fn read_attr_value(&mut self) -> Result<String, XmlError> {
        let quote = match self.peek() {
            Some(q @ (b'"' | b'\'')) => q,
            _ => return Err(XmlError::Malformed("attribute value")),
        };
        self.i += 1;
        let start = self.i;
        let Some(len) = self.input[start..].find(char::from(quote)) else {
            return Err(XmlError::Unterminated("attribute value"));
        };
        self.i = start + len + 1; // closing quote
        Ok(decode_entities(&self.input[start..start + len]))
    }
}

#[inline]
fn append_text<'a>(text: &mut Cow<'a, str>, run: &'a str) {
    if text.is_empty() {
        // Leading indentation cannot survive the final trim. Borrow the first
        // meaningful run; parent-only whitespace then never needs a buffer.
        *text = Cow::Borrowed(trim_text_start(run));
    } else if !run.is_empty() {
        match text {
            Cow::Borrowed(previous) => {
                let mut joined = String::with_capacity(previous.len() + run.len());
                joined.push_str(previous);
                joined.push_str(run);
                *text = Cow::Owned(joined);
            }
            Cow::Owned(text) => text.push_str(run),
        }
    }
}

// Most profile content consists of ASCII scores, dates and indentation. Trim
// those without decoding a Unicode scalar per byte; fall back at the first
// non-ASCII byte so the legacy Unicode whitespace semantics remain exact.
#[inline]
fn trim_text_start(mut text: &str) -> &str {
    let n = text
        .as_bytes()
        .iter()
        .take_while(|&&b| matches!(b, b' ' | b'\t'..=b'\r'))
        .count();
    text = &text[n..];
    if text.as_bytes().first().is_some_and(|&b| !b.is_ascii()) {
        text.trim_start()
    } else {
        text
    }
}

#[inline]
fn trim_text_end(mut text: &str) -> &str {
    let n = text
        .as_bytes()
        .iter()
        .rev()
        .take_while(|&&b| matches!(b, b' ' | b'\t'..=b'\r'))
        .count();
    text = &text[..text.len() - n];
    if text.as_bytes().last().is_some_and(|&b| !b.is_ascii()) {
        text.trim_end()
    } else {
        text
    }
}

fn trim_string_in_place(text: &mut String) {
    let trimmed = text.trim();
    let start = trimmed.as_ptr() as usize - text.as_ptr() as usize;
    let end = start + trimmed.len();
    text.truncate(end);
    if start != 0 {
        drop(text.drain(..start));
    }
}

/// Decodes the five predefined XML entities and numeric character references.
fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    append_decoded_entities(&mut out, s);
    out
}

fn append_decoded_entities(out: &mut String, s: &str) {
    let Some(mut amp) = s.find('&') else {
        out.push_str(s);
        return;
    };
    out.reserve(s.len());
    let mut start = 0;
    let mut semi = 0;
    loop {
        if start < amp {
            out.push_str(&s[start..amp]);
        }
        // Recognize the fixed spellings without searching for their delimiter.
        let (decoded, end) = if let Some((ch, len)) = predefined_entity(&s[amp + 1..]) {
            (Some(ch), amp + 1 + len)
        } else {
            // Unknown references may contain another ampersand before the same
            // semicolon. Search it only once, even for long malformed runs.
            if semi <= amp {
                let Some(offset) = s[amp + 1..].find(';') else {
                    out.push_str(&s[amp..]);
                    return;
                };
                semi = amp + 1 + offset;
            }
            (decode_numeric_entity(&s[amp + 1..semi]), semi + 1)
        };
        start = if let Some(ch) = decoded {
            out.push(ch);
            end
        } else {
            out.push('&');
            amp + 1
        };
        if s.as_bytes().get(start) == Some(&b'&') {
            amp = start;
            continue;
        }
        let Some(offset) = s[start..].find('&') else {
            out.push_str(&s[start..]);
            return;
        };
        amp = start + offset;
    }
}

#[inline]
fn predefined_entity(s: &str) -> Option<(char, usize)> {
    match s.as_bytes() {
        [b'a', b'm', b'p', b';', ..] => Some(('&', 4)),
        [b'l', b't', b';', ..] => Some(('<', 3)),
        [b'g', b't', b';', ..] => Some(('>', 3)),
        [b'q', b'u', b'o', b't', b';', ..] => Some(('"', 5)),
        [b'a', b'p', b'o', b's', b';', ..] => Some(('\'', 5)),
        _ => None,
    }
}

fn decode_numeric_entity(entity: &str) -> Option<char> {
    let rest = entity.strip_prefix('#')?;
    let code = if let Some(hex) = rest.strip_prefix(['x', 'X']) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        rest.parse::<u32>().ok()?
    };
    char::from_u32(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_profile_reader_compatibility() {
        let root = parse("<Stats flag dup='one' dup='two'><Score>\u{2003}\u{b} 42 \u{85} </Other></Stats><Ignored/>").unwrap();
        assert_eq!(root.attr("flag"), Some(""));
        assert_eq!(root.attr("dup"), Some("one"));
        assert_eq!(root.attrs.len(), 3);
        assert_eq!(root.child_text("Score"), "42");
        for text in [
            "",
            "\u{b}\t \r\n",
            " café ",
            "\u{2003}\u{85}☕\u{3000}\u{b}",
            "a\u{3000}b",
        ] {
            assert_eq!(trim_text_start(text), text.trim_start());
            assert_eq!(trim_text_end(text), text.trim_end());
        }
        assert_eq!(
            parse("<Stats value='&unrecognized; &#X41;'/>")
                .unwrap()
                .attr("value"),
            Some("&unrecognized; A")
        );
    }

    #[test]
    fn parses_nested_with_attrs_and_text() {
        let xml = r#"<?xml version="1.0"?>
        <!-- a comment -->
        <Stats>
          <SongScores>
            <Song Dir="Songs/Pack/Song &amp; Friends/">
              <Steps StepsType="dance-single" Difficulty="Hard">
                <HighScoreList>
                  <NumTimesPlayed>3</NumTimesPlayed>
                  <HighScore>
                    <Grade>Grade_Tier01</Grade>
                    <PercentDP>0.9912</PercentDP>
                  </HighScore>
                </HighScoreList>
              </Steps>
            </Song>
          </SongScores>
        </Stats>"#;
        let root = parse(xml).expect("parse");
        assert_eq!(root.tag, "Stats");
        let song = root
            .child("SongScores")
            .and_then(|s| s.child("Song"))
            .expect("song");
        assert_eq!(song.attr("Dir"), Some("Songs/Pack/Song & Friends/"));
        let steps = song.child("Steps").expect("steps");
        assert_eq!(steps.attr("StepsType"), Some("dance-single"));
        assert_eq!(steps.attr("Difficulty"), Some("Hard"));
        let hs = steps
            .child("HighScoreList")
            .and_then(|l| l.child("HighScore"))
            .expect("hs");
        assert_eq!(hs.child_text("Grade"), "Grade_Tier01");
        assert_eq!(hs.child_parse::<f64>("PercentDP"), Some(0.9912));
    }

    #[test]
    fn handles_self_closing_and_entities() {
        let xml = r#"<root><W1>5</W1><Empty/><Note text="a &lt; b &#65;"/></root>"#;
        let root = parse(xml).expect("parse");
        assert_eq!(root.child_parse::<u32>("W1"), Some(5));
        assert!(root.child("Empty").is_some());
        assert_eq!(root.child("Note").unwrap().attr("text"), Some("a < b A"));
    }

    #[test]
    fn counts_repeated_children() {
        let xml = "<l><h>1</h><h>2</h><h>3</h></l>";
        let root = parse(xml).expect("parse");
        assert_eq!(root.children_named("h").count(), 3);
    }

    #[test]
    fn direct_entity_decode_matches_owned_decode_and_reuses_capacity() {
        let input = "plain café &amp; tea &#x2615; &unknown;";
        let expected = decode_entities(input);
        let mut actual = String::with_capacity(input.len() * 2);
        let allocation = actual.as_ptr();
        append_decoded_entities(&mut actual, input);
        assert_eq!(actual, expected);
        assert_eq!(actual.as_ptr(), allocation);
    }

    #[test]
    fn parses_direct_text_cdata_unknown_entities_and_spaced_closing_tags() {
        let xml = r#"<Stats label="A &amp; B">
            prefix &lt; <Empty></Empty   >
            <Score id="1">  café &#x2615;  </Score>
            <Score id="2"><![CDATA[  raw & text  ]]></Score>
            suffix &unknown;
        </Stats   >"#;
        let root = parse(xml).expect("parse");

        assert_eq!(root.tag, "Stats");
        assert_eq!(root.attr("label"), Some("A & B"));
        assert!(root.text.starts_with("prefix <"));
        assert!(root.text.ends_with("suffix &unknown;"));
        assert_eq!(root.children[0].tag, "Empty");
        assert_eq!(root.children[1].attr("id"), Some("1"));
        assert_eq!(root.children[1].text, "café ☕");
        assert_eq!(root.children[2].attr("id"), Some("2"));
        assert_eq!(root.children[2].text, "raw & text");
    }

    #[test]
    fn trim_in_place_preserves_storage_and_unicode_boundaries() {
        let mut text = String::with_capacity(64);
        text.push_str(" \n\t café ☕ \r\n ");
        let allocation = text.as_ptr();
        let capacity = text.capacity();
        trim_string_in_place(&mut text);
        assert_eq!(text, "café ☕");
        assert_eq!(text.as_ptr(), allocation);
        assert_eq!(text.capacity(), capacity);

        text.clear();
        text.push_str(" \t\n ");
        trim_string_in_place(&mut text);
        assert!(text.is_empty());
        assert_eq!(text.as_ptr(), allocation);
    }
}
