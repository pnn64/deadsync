use std::borrow::Cow;

/// An attribute-only XML element. The tag and attribute names, and values that
/// contain no entities, borrow the original UTF-8 document.
#[derive(Debug, PartialEq, Eq)]
pub struct AttributeNode<'a> {
    pub tag: &'a str,
    pub attributes: Vec<(&'a str, Cow<'a, str>)>,
    pub children: Vec<Self>,
}

impl AttributeNode<'_> {
    #[inline]
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_ref())
    }
}

const ROOT_ERROR: &str = "legacy actor XML requires one complete root element";
const DEPTH_ERROR: &str = "legacy actor XML exceeds 128 nested elements";
const TAG_ERROR: &str = "syntax error: tag not closed: `>` not found before end of input";
const REF_ERROR: &str = "ill-formed document: entity or character reference not closed: `;` not found before end of input";

/// Read legacy actor declarations, preserving attribute spelling, ordering,
/// line breaks, and the original reader's single-root and depth checks. Text,
/// CDATA, comments, processing instructions and DTDs are not materialized.
pub fn parse_attribute_tree(input: &str) -> Result<AttributeNode<'_>, String> {
    let mut cursor = Cursor(input.strip_prefix('\u{feff}').unwrap_or(input));
    let mut root = None;
    let mut multiple = false;
    while let Some(tag) = cursor.next_tag()? {
        let node = cursor.element(tag, 0)?;
        multiple |= root.replace(node).is_some();
    }
    if multiple {
        return Err(ROOT_ERROR.into());
    }
    root.ok_or_else(|| ROOT_ERROR.into())
}

struct Cursor<'a>(&'a str);

#[inline]
fn whitespace(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

#[inline]
fn skip_ws(bytes: &[u8], i: &mut usize) {
    *i += bytes[*i..]
        .iter()
        .position(|&b| !whitespace(b))
        .unwrap_or(bytes.len() - *i);
}

impl<'a> Cursor<'a> {
    // Non-element events are discarded, but dangling references still fail as
    // they did in the previous reader, even in otherwise ignored text.
    fn next_tag(&mut self) -> Result<Option<&'a str>, String> {
        loop {
            let end = self.0.find('<').unwrap_or(self.0.len());
            let mut text = &self.0[..end];
            while let Some(amp) = text.find('&') {
                let suffix = &text[amp + 1..];
                let Some(semi) = suffix.find(['&', ';']) else {
                    return Err(REF_ERROR.into());
                };
                if suffix.as_bytes()[semi] != b';' {
                    return Err(REF_ERROR.into());
                }
                text = &suffix[semi + 1..];
            }
            self.0 = &self.0[end..];
            if self.0.is_empty() {
                return Ok(None);
            }
            if self.0.starts_with("<!--") {
                self.skip_markup(
                    4,
                    "-->",
                    "syntax error: comment not closed: `-->` not found before end of input",
                )?;
            } else if self.0.starts_with("<![CDATA[") {
                self.skip_markup(
                    9,
                    "]]>",
                    "syntax error: CDATA not closed: `]]>` not found before end of input",
                )?;
            } else if self.0.starts_with("<?") {
                let is_decl = self.0[2..].starts_with("xml")
                    && self
                        .0
                        .as_bytes()
                        .get(5)
                        .is_none_or(|&b| whitespace(b) || b == b'?');
                self.skip_markup(
                    2,
                    "?>",
                    if is_decl {
                        "syntax error: XML declaration not closed: `?>` not found before end of input"
                    } else {
                        "syntax error: processing instruction not closed: `?>` not found before end of input"
                    },
                )?;
            } else if self.0.starts_with("<!") {
                self.skip_doctype()?;
            } else {
                self.0 = &self.0[1..];
                return self.take_tag().map(Some);
            }
        }
    }

    #[cold]
    fn skip_markup(&mut self, start: usize, terminator: &str, error: &str) -> Result<(), String> {
        let end = self.0[start..]
            .find(terminator)
            .ok_or_else(|| error.to_owned())?;
        self.0 = &self.0[start + end + terminator.len()..];
        Ok(())
    }

    // Find the tag end outside quoted regions. This also supports literal
    // '<' and '>' inside Lua command attributes, just like the previous reader.
    #[inline]
    fn take_tag(&mut self) -> Result<&'a str, String> {
        let input = self.0;
        let mut i = 0;
        loop {
            let Some(n) = input.as_bytes()[i..]
                .iter()
                .position(|&b| matches!(b, b'>' | b'\'' | b'"'))
            else {
                return Err(TAG_ERROR.into());
            };
            i += n;
            let q = input.as_bytes()[i];
            if q == b'>' {
                self.0 = &input[i + 1..];
                return Ok(&input[..i]);
            }
            i += 1;
            let Some(n) = input[i..].find(char::from(q)) else {
                return Err(if q == b'\'' {
                    "syntax error: attribute value not closed: `'` not found before end of input"
                } else {
                    "syntax error: attribute value not closed: `\"` not found before end of input"
                }
                .into());
            };
            i += n + 1;
        }
    }

    #[cold]
    fn skip_doctype(&mut self) -> Result<(), String> {
        const DTD_ERROR: &str =
            "syntax error: DOCTYPE not closed: `>` not found before end of input";
        if !self
            .0
            .as_bytes()
            .get(..9)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"<!DOCTYPE"))
        {
            return Err(match self.0.as_bytes().get(2) {
                Some(b'[') => "syntax error: CDATA not closed: `]]>` not found before end of input",
                Some(b'-') => {
                    "syntax error: comment not closed: `-->` not found before end of input"
                }
                Some(b'd' | b'D') => DTD_ERROR,
                _ => "syntax error: unknown or missed symbol in markup",
            }
            .into());
        }
        let input = &self.0[9..];
        let mut subset = false;
        let mut i = 0;
        while let Some(&b) = input.as_bytes().get(i) {
            match b {
                b'\'' | b'"' => {
                    let n = input[i + 1..].find(char::from(b)).ok_or(DTD_ERROR)?;
                    i += n + 2;
                    continue;
                }
                b'[' => subset = true,
                b']' => subset = false,
                b'>' if !subset => {
                    if input.as_bytes()[..i].iter().all(|&b| whitespace(b)) {
                        return Err(
                            "ill-formed document: `<!DOCTYPE>` declaration does not contain a name of a document type"
                                .into(),
                        );
                    }
                    self.0 = &input[i + 1..];
                    return Ok(());
                }
                b'<' if subset => {
                    let mut declaration = Cursor(&input[i..]);
                    if declaration.0.starts_with("<!--") {
                        declaration.skip_markup(4, "-->", DTD_ERROR)?;
                    } else if declaration.0.starts_with("<?") {
                        declaration.skip_markup(2, "?>", DTD_ERROR)?;
                    } else {
                        declaration.0 = &declaration.0[1..];
                        declaration.take_tag().map_err(|_| DTD_ERROR.to_owned())?;
                    }
                    i = input.len() - declaration.0.len();
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
        Err(DTD_ERROR.into())
    }

    fn element(&mut self, tag: &'a str, depth: usize) -> Result<AttributeNode<'a>, String> {
        if let Some(end) = tag.strip_prefix('/') {
            return Err(format!(
                "ill-formed document: close tag `</{}>` does not match any open tag",
                end_name(end)
            ));
        }
        let (tag, empty) = match tag.strip_suffix('/') {
            Some(tag) => (tag, true),
            None => (tag, false),
        };
        if !empty && depth >= 128 {
            return Err(DEPTH_ERROR.into());
        }
        let name_end = tag
            .as_bytes()
            .iter()
            .position(|&b| whitespace(b))
            .unwrap_or(tag.len());
        let name = &tag[..name_end];
        let mut node = AttributeNode {
            tag: name,
            attributes: attributes(tag, name_end)?,
            children: Vec::new(),
        };
        if !empty {
            loop {
                let next = self.next_tag()?.ok_or(ROOT_ERROR)?;
                if let Some(end) = next.strip_prefix('/') {
                    let end = end_name(end);
                    if end != name {
                        return Err(format!(
                            "ill-formed document: expected `</{name}>`, but `</{end}>` was found"
                        ));
                    }
                    break;
                }
                node.children.push(self.element(next, depth + 1)?);
            }
        }
        Ok(node)
    }
}

#[inline]
fn end_name(content: &str) -> &str {
    let end = content.as_bytes().iter().rposition(|&b| !whitespace(b));
    end.map_or(content, |i| &content[..i + 1])
}

fn attributes(tag: &str, mut i: usize) -> Result<Vec<(&str, Cow<'_, str>)>, String> {
    let bytes = tag.as_bytes();
    let mut out: Vec<(&str, Cow<'_, str>)> = Vec::new();
    loop {
        skip_ws(bytes, &mut i);
        if i == bytes.len() {
            return Ok(out);
        }
        let start = i;
        i += 1;
        i += bytes[i..]
            .iter()
            .position(|&b| b == b'=' || whitespace(b))
            .unwrap_or(bytes.len() - i);
        let name = &tag[start..i];
        skip_ws(bytes, &mut i);
        if bytes.get(i) != Some(&b'=') {
            return Err(format!(
                "position {i}: attribute key must be directly followed by `=` or space"
            ));
        }
        if let Some((previous, _)) = out.iter().find(|(previous, _)| *previous == name) {
            let previous = previous.as_ptr() as usize - tag.as_ptr() as usize;
            return Err(format!(
                "position {start}: duplicated attribute, previous declaration at position {previous}"
            ));
        }
        i += 1;
        skip_ws(bytes, &mut i);
        let q = match bytes.get(i) {
            Some(q @ (b'\'' | b'"')) => *q,
            None => {
                return Err(format!(
                    "position {i}: `=` must be followed by an attribute value"
                ));
            }
            _ => {
                return Err(format!(
                    "position {i}: attribute value must be enclosed in `\"` or `'`"
                ));
            }
        };
        i += 1;
        let Some(n) = tag[i..].find(char::from(q)) else {
            return Err(format!(
                "position {}: missing closing quote `{}` in attribute value",
                tag.len(),
                char::from(q)
            ));
        };
        out.push((name, entities(&tag[i..i + n])?));
        i += n + 1;
    }
}

#[inline]
fn entities(text: &str) -> Result<Cow<'_, str>, String> {
    match text.find('&') {
        Some(amp) => decode_entities(text, amp).map(Cow::Owned),
        None => Ok(Cow::Borrowed(text)),
    }
}

#[cold]
fn decode_entities(text: &str, mut amp: usize) -> Result<String, String> {
    let mut output = String::with_capacity(text.len());
    let mut start = 0;
    loop {
        output.push_str(&text[start..amp]);
        let suffix = &text[amp + 1..];
        let end = suffix
            .find(['&', ';'])
            .filter(|&i| suffix.as_bytes()[i] == b';')
            .ok_or_else(|| {
                format!(
                    "Error while escaping character at range {:?}: Cannot find ';' after '&'",
                    amp..text.len()
                )
            })?;
        let name = &suffix[..end];
        let ch = if let Some((ch, len)) = super::predefined_entity(suffix)
            && len == end + 1
        {
            ch
        } else if let Some(number) = name.strip_prefix('#') {
            numeric_entity(number)
                .map_err(|error| format!("invalid character reference: {error}"))?
        } else {
            return Err(format!(
                "at {:?}: unrecognized entity `{name}`",
                amp + 1..amp + 1 + end
            ));
        };
        output.push(ch);
        start = amp + end + 2;
        let Some(n) = text[start..].find('&') else {
            output.push_str(&text[start..]);
            return Ok(output);
        };
        amp = start + n;
    }
}

fn numeric_entity(number: &str) -> Result<char, String> {
    let (digits, radix) = number.strip_prefix('x').map_or((number, 10), |n| (n, 16));
    if digits.starts_with(['+', '-']) {
        return Err("unexpected number sign".into());
    }
    let n = u32::from_str_radix(digits, radix).map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("0x0 character is not permitted in XML".into());
    }
    char::from_u32(n).ok_or_else(|| format!("`{n}` is not a valid codepoint"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrows_names_and_unchanged_values_and_preserves_command_text() {
        let input = "\u{feff}<?xml version='1.0'?><!-- comment -->\n<ActorFrame> \
            <children>\n<Layer Type='Quad' Name='café' OnCommand=\"%function(self)\n \
            if 1 < 2 and 2 &lt; 3 then self:x(3) end\nend\"/>\n\
            <![CDATA[ignored < &]]>ignored &unknown; </children></ActorFrame   >";
        let root = parse_attribute_tree(input).unwrap();
        let layer = &root.children[0].children[0];
        assert_eq!(layer.tag, "Layer");
        assert_eq!(layer.attributes[0].0, "Type");
        assert!(matches!(layer.attributes[0].1, Cow::Borrowed("Quad")));
        assert!(matches!(layer.attributes[1].1, Cow::Borrowed("café")));
        assert!(matches!(layer.attributes[2].1, Cow::Owned(_)));
        assert_eq!(
            layer.attr("OnCommand"),
            Some("%function(self)\n if 1 < 2 and 2 < 3 then self:x(3) end\nend")
        );
        let source = input.as_bytes().as_ptr_range();
        assert!(source.contains(&layer.tag.as_ptr()));
        assert!(source.contains(&layer.attributes[1].1.as_ptr()));
    }

    #[test]
    fn handles_prolog_internal_subset_and_references_without_resolving_dtd() {
        let input = "<!DOCTYPE Actor [<!-- comment -->\n<!ELEMENT Actor ANY>\n\
            <!ENTITY ignored 'a > b'>]><?pi data?>\n\
            <Actor a='&amp;&lt;&gt;&quot;&apos;&#65;&#x2615;'/>";
        assert_eq!(
            parse_attribute_tree(input).unwrap().attr("a"),
            Some("&<>\"'A☕")
        );
    }

    #[test]
    fn preserves_legacy_error_diagnostics() {
        for (input, expected) in [
            ("", ROOT_ERROR),
            ("<A/><B/>", ROOT_ERROR),
            ("<A>", ROOT_ERROR),
            (
                "<A><B/></C>",
                "ill-formed document: expected `</A>`, but `</C>` was found",
            ),
            (
                "</A>",
                "ill-formed document: close tag `</A>` does not match any open tag",
            ),
            (
                "<A a='1' a='2'/>",
                "position 8: duplicated attribute, previous declaration at position 2",
            ),
            (
                "<A a=x/>",
                "position 4: attribute value must be enclosed in `\"` or `'`",
            ),
            (
                "<A a='&unknown;'/>",
                "at 1..8: unrecognized entity `unknown`",
            ),
            (
                "<A a='&#0;'/>",
                "invalid character reference: 0x0 character is not permitted in XML",
            ),
            (
                "<A a='&#x+5;'/>",
                "invalid character reference: unexpected number sign",
            ),
            ("<A>text &</A>", REF_ERROR),
            (
                "<A a='missing quote>",
                "syntax error: attribute value not closed: `'` not found before end of input",
            ),
        ] {
            assert_eq!(
                parse_attribute_tree(input).unwrap_err(),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn preserves_depth_limit_and_empty_element_at_the_limit() {
        let valid = "<A>".repeat(128) + "<B/>" + &"</A>".repeat(128);
        assert!(parse_attribute_tree(&valid).is_ok());
        let too_deep = "<A>".repeat(129) + &"</A>".repeat(129);
        assert_eq!(parse_attribute_tree(&too_deep).unwrap_err(), DEPTH_ERROR);
    }
}
