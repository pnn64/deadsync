//! Bounded DER reader for X.509 v3 certificates and ECDSA signatures.
//! The pinned verifier limits individual values to fewer than 65535 bytes.
use super::Error;

pub(super) struct Reader<'a>(pub &'a [u8]);
impl<'a> Reader<'a> {
    #[inline]
    pub fn take(&mut self, expected: u8) -> Result<&'a [u8], Error> {
        let [tag, first, tail @ ..] = self.0 else {
            return Err(Error::Der);
        };
        if *tag != expected {
            return Err(Error::Der);
        }
        let (len, data) = match (*first, tail) {
            (n @ 0..=127, rest) => (n as usize, rest),
            (0x81, [n, rest @ ..]) if *n >= 128 => (*n as usize, rest),
            (0x82, [hi, lo, rest @ ..]) if *hi != 0 && (*hi, *lo) != (255, 255) => {
                (u16::from_be_bytes([*hi, *lo]) as usize, rest)
            }
            _ => return Err(Error::Der),
        };
        let (item, rest) = data.split_at_checked(len).ok_or(Error::Der)?;
        self.0 = rest;
        Ok(item)
    }

    pub fn encoded(&mut self, tag: u8) -> Result<(&'a [u8], &'a [u8]), Error> {
        let all = self.0;
        let item = self.take(tag)?;
        Ok((&all[..all.len() - self.0.len()], item))
    }

    pub fn only(mut self, tag: u8) -> Result<&'a [u8], Error> {
        let v = self.take(tag)?;
        self.end()?;
        Ok(v)
    }

    pub fn bits(&mut self) -> Result<&'a [u8], Error> {
        self.take(3)?.strip_prefix(&[0]).ok_or(Error::Der)
    }

    pub fn end(self) -> Result<(), Error> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Der)
        }
    }

    pub fn positive(&mut self) -> Result<&'a [u8], Error> {
        let value = self.take(2)?;
        match value {
            [0, 128..=255, ..] => Ok(&value[1..]),
            n @ [1..=127, ..] => Ok(n),
            _ => Err(Error::Der),
        }
    }
}
