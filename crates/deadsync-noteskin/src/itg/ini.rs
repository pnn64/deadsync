use std::fs;
use std::path::Path;

/// A section owns the text for all its keys and values. The sorted index
/// moves only offsets, and a fallback can donate an entire missing section.
#[derive(Debug, Clone, Default)]
pub(super) struct IniSection {
    text: String,
    entries: Vec<Entry>,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    prefix: u64,
    start: usize,
    value: usize,
    end: usize,
}

// The most significant bytes sort in the same order as the UTF-8 bytes.
// Equal prefixes still compare the complete key, including any NUL bytes.
fn key_prefix(key: &[u8]) -> u64 {
    let len = key.len().min(8);
    let mut prefix = [0; 8];
    prefix[..len].copy_from_slice(&key[..len]);
    u64::from_be_bytes(prefix)
}

impl IniSection {
    fn key(&self, entry: Entry) -> &str {
        &self.text[entry.start..entry.value]
    }

    fn value(&self, entry: Entry) -> &str {
        &self.text[entry.value..entry.end]
    }

    fn search(&self, key: &str) -> Result<usize, usize> {
        let mut folded = [0; 64];
        if let Some(dest) = folded.get_mut(..key.len()) {
            dest.copy_from_slice(key.as_bytes());
            dest.make_ascii_lowercase();
            self.search_folded(dest, key_prefix(dest))
        } else {
            self.entries.binary_search_by(|entry| {
                self.key(*entry)
                    .bytes()
                    .cmp(key.bytes().map(|byte| byte.to_ascii_lowercase()))
            })
        }
    }

    fn search_folded(&self, key: &[u8], prefix: u64) -> Result<usize, usize> {
        let text = self.text.as_bytes();
        self.entries.binary_search_by(|entry| {
            entry
                .prefix
                .cmp(&prefix)
                .then_with(|| text[entry.start..entry.value].cmp(key))
        })
    }

    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.search(key)
            .ok()
            .map(|idx| self.value(self.entries[idx]))
    }

    fn push_text(&mut self, key: &str, value: &str) -> Entry {
        let start = self.text.len();
        self.text.push_str(key);
        self.text[start..].make_ascii_lowercase();
        let value_start = self.text.len();
        self.text.push_str(value);
        Entry {
            prefix: key_prefix(&self.text.as_bytes()[start..value_start]),
            start,
            value: value_start,
            end: self.text.len(),
        }
    }

    fn set(&mut self, key: &str, value: &str) {
        let entry = self.push_text(key, value);
        let slot = self.search_folded(self.key(entry).as_bytes(), entry.prefix);
        match slot {
            Ok(slot) => self.entries[slot] = entry,
            Err(slot) => self.entries.insert(slot, entry),
        }
    }

    fn merge_missing_from(&mut self, other: &Self) {
        for &entry in &other.entries {
            let key = other.key(entry);
            if let Err(slot) = self.search_folded(key.as_bytes(), entry.prefix) {
                let entry = self.push_text(key, other.value(entry));
                self.entries.insert(slot, entry);
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct IniData {
    sections: Vec<(String, IniSection)>,
}

impl IniData {
    pub fn parse_file(path: &Path) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(content) => Ok(Self::parse(&content)),
            Err(_) if !path.is_file() => Ok(Self::default()),
            Err(e) => Err(format!("failed to read ini '{}': {e}", path.display())),
        }
    }

    pub(super) fn parse(content: &str) -> Self {
        let mut out = Self::default();
        let mut section = None;
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with([';', '#']) {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') && line.len() > 2 {
                section = Some(out.section_index(line[1..line.len() - 1].trim()));
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            if !key.is_empty() {
                let idx = *section.get_or_insert_with(|| out.section_index(""));
                out.sections[idx].1.set(key, value.trim());
            }
        }
        out
    }

    fn find_section(&self, name: &str) -> Option<usize> {
        self.sections
            .iter()
            .position(|(key, _)| key.eq_ignore_ascii_case(name))
    }

    pub(super) fn section(&self, name: &str) -> Option<&IniSection> {
        self.find_section(name).map(|idx| &self.sections[idx].1)
    }

    fn section_index(&mut self, name: &str) -> usize {
        self.find_section(name).unwrap_or_else(|| {
            let idx = self.sections.len();
            self.sections
                .push((name.to_ascii_lowercase(), IniSection::default()));
            idx
        })
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.section(section)?.get(key)
    }

    pub(crate) fn set(&mut self, section: &str, key: &str, value: &str) {
        let idx = self.section_index(section);
        self.sections[idx].1.set(key, value);
    }

    pub(crate) fn merge_missing_owned(&mut self, other: Self) {
        if self.sections.is_empty() {
            *self = other;
            return;
        }
        for (name, section) in other.sections {
            if let Some(idx) = self.find_section(&name) {
                self.sections[idx].1.merge_missing_from(&section);
            } else {
                self.sections.push((name, section));
            }
        }
    }

    pub fn merge_missing_from(&mut self, other: &Self) {
        for (name, section) in &other.sections {
            if let Some(idx) = self.find_section(name) {
                self.sections[idx].1.merge_missing_from(section);
            } else {
                self.sections.push((name.clone(), section.clone()));
            }
        }
    }
}
