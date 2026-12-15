// Callers handle the optional terminal dot on reference names and
// leading dot on constraints. A SAN wildcard must cover a whole label.
pub(super) fn labels(name: &[u8]) -> bool {
    let mut numeric = false;
    for label in name.split(|&b| b == b'.') {
        if label.is_empty() || label.len() > 63 || label[0] == b'-' || label.last() == Some(&b'-') {
            return false;
        }
        numeric = true;
        for &b in label {
            match b {
                b'0'..=b'9' => (),
                b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'-' => numeric = false,
                _ => return false,
            }
        }
    }
    !numeric
}
