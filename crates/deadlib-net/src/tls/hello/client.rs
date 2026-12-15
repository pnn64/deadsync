use super::*;

// Matching the reference client's randomized extension order requires the
// Jenkins 32-bit integer mix of the connection seed and extension number.
// Keep the seed across retries. The PSK extension always goes last.
fn rank(seed: u16, kind: u16) -> u32 {
    use core::num::Wrapping as W;
    let mut x = W((u32::from(seed) << 16) | u32::from(kind));
    x = x * W(4097) + W(0x7ed55d16);
    x = x ^ (x >> 19) ^ W(0xc761c23c);
    x = x * W(33) + W(0x165667b1);
    x = (x + W(0xd3a2646c)) ^ (x << 9);
    x = x * W(9) + W(0xfd7046c5);
    (x ^ (x >> 16) ^ W(0xb55a4f09)).0
}

struct Writer<'a> {
    out: &'a mut [u8],
    pos: usize,
}
impl Writer<'_> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let dst = self.out[self.pos..]
            .get_mut(..bytes.len())
            .ok_or(Error::ShortBuffer)?;
        dst.copy_from_slice(bytes);
        self.pos += bytes.len();
        Ok(())
    }
    fn word(&mut self, n: u16) -> Result<(), Error> {
        self.put(&n.to_be_bytes())
    }
    fn short(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.put(&[u8::try_from(bytes.len()).map_err(|_| Error::Length)?])?;
        self.put(bytes)
    }
    fn vector(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.word(u16::try_from(bytes.len()).map_err(|_| Error::Length)?)?;
        self.put(bytes)
    }
    // Reserve the length once and fill it after writing the nested fields.
    fn list(&mut self, write: impl FnOnce(&mut Self) -> Result<(), Error>) -> Result<(), Error> {
        let at = self.pos;
        self.word(0)?;
        write(self)?;
        let n = u16::try_from(self.pos - at - 2).map_err(|_| Error::Length)?;
        self.out[at..at + 2].copy_from_slice(&n.to_be_bytes());
        Ok(())
    }
}

impl ClientHello<'_> {
    /// On error discard the partially written buffer. The caller supplies
    /// already generated public shares and fresh random values.
    pub fn encode<'b>(&self, out: &'b mut [u8]) -> Result<&'b mut [u8], Error> {
        if self.session.len() > 32 {
            return Err(Error::Session);
        }
        let mut w = Writer { out, pos: 0 };
        w.put(&[1, 0, 0, 0, 3, 3])?;
        w.put(self.random)?;
        w.short(self.session)?;
        w.put(&self.suites.wire[..usize::from(self.suites.len)])?;
        w.put(&[1, 0])?; // null compression
        let mut order = [(0u32, 0u16); 12];
        let mut count = 0;
        for kind in [0, 5, 10, 11, 13, 16, 23, 35, 43, 44, 45, 51] {
            let enabled = match kind {
                0 => self.dns.is_some(),
                16 => !self.alpn.wire().is_empty(),
                35 => self.suites.tls12 && self.resume.offers_ticket(),
                45 | 51 => self.suites.tls13,
                44 => self.retry.is_some_and(|r| r.cookie.is_some()),
                _ => true,
            };
            if enabled {
                order[count] = (rank(self.seed, kind), kind);
                count += 1;
            }
        }
        let order = &mut order[..count];
        order.sort_unstable();
        w.list(|w| {
            for &(_, kind) in order.iter() {
                w.word(kind)?;
                w.list(|w| self.extension(kind, w))?;
            }
            if let Resume::Tls13 {
                ticket,
                age,
                suite,
                binder,
            } = self.resume
            {
                if !TLS13.contains(&suite) || ticket.is_empty() || binder.len() != hash_len(suite) {
                    return Err(Error::Psk);
                }
                if !self.offers_psk(suite) {
                    return Ok(());
                }
                w.word(41)?;
                w.list(|w| {
                    w.list(|w| {
                        w.vector(ticket)?;
                        w.put(&age.to_be_bytes())
                    })?;
                    w.list(|w| w.short(binder))
                })?;
            }
            Ok(())
        })?;
        let n = (w.pos - 4) as u32;
        w.out[1..4].copy_from_slice(&n.to_be_bytes()[1..]);
        Ok(&mut w.out[..w.pos])
    }

    /// Sign a resumed offer after all enclosing lengths have been filled.
    /// On retry the signer must include the earlier message_hash and retry.
    pub fn encode_resuming<'b, B: AsRef<[u8]>>(
        &self,
        out: &'b mut [u8],
        sign: impl FnOnce(&[u8]) -> B,
    ) -> Result<&'b [u8], Error> {
        let Resume::Tls13 { binder, suite, .. } = self.resume else {
            return Err(Error::Psk);
        };
        let msg = self.encode(out)?;
        // A retry selecting an incompatible hash drops the PSK entirely.
        if !self.offers_psk(suite) {
            return Ok(msg);
        }
        let (prefix, binders) = msg.split_at_mut(msg.len() - binder.len() - 3);
        let tag = sign(prefix);
        if tag.as_ref().len() != binder.len() {
            return Err(Error::Psk);
        }
        binders[3..].copy_from_slice(tag.as_ref());
        Ok(msg)
    }

    fn extension(&self, kind: u16, w: &mut Writer<'_>) -> Result<(), Error> {
        match kind {
            0 => w.list(|w| {
                let name = self.dns.unwrap();
                let name = name.strip_suffix('.').unwrap_or(name);
                if name.is_empty() || name.len() > 253 || !name.is_ascii() {
                    return Err(Error::Length);
                }
                w.put(&[0])?;
                w.vector(name.as_bytes())
            }),
            5 => w.put(&[1, 0, 0, 0, 0]), // OCSP
            10 => {
                let groups = if self.suites.tls13 {
                    &GROUPS[..]
                } else {
                    &GROUPS[1..]
                };
                w.word((groups.len() * 2) as u16)?;
                for &g in groups {
                    w.word(g)?;
                }
                Ok(())
            }
            11 => w.put(&[1, 0]),
            13 => {
                // A TLS 1.2-only offer omits the final three ML-DSA schemes.
                const SIGNATURES: &[u8] = &[
                    5, 3, 4, 3, 6, 3, 8, 7, 8, 6, 8, 5, 8, 4, 6, 1, 5, 1, 4, 1, 9, 4, 9, 5, 9, 6,
                ];
                w.vector(if self.suites.tls13 {
                    SIGNATURES
                } else {
                    &SIGNATURES[..20]
                })
            }
            16 => w.vector(self.alpn.wire()),
            23 => Ok(()),
            35 => {
                if let Resume::Tls12(ticket) = self.resume {
                    w.put(ticket)
                } else {
                    Ok(())
                }
            }
            43 if !self.suites.tls13 => w.put(&[2, 3, 3]),
            43 if !self.suites.tls12 => w.put(&[2, 3, 4]),
            43 => w.put(&[4, 3, 4, 3, 3]),
            44 => {
                let cookie = self.retry.unwrap().cookie.unwrap();
                if cookie.is_empty() {
                    return Err(Error::InvalidOffer);
                }
                w.vector(cookie)
            }
            45 => w.put(&[1, 1]), // psk_dhe_ke
            51 => w.list(|w| {
                if self.shares.is_empty() {
                    return Err(Error::Group);
                }
                if let Some(group) = self.retry.and_then(|r| r.group)
                    && (self.shares.len() != 1 || self.shares[0].group != group)
                {
                    return Err(Error::InvalidOffer);
                }
                let mut last = 0;
                for share in self.shares {
                    let (position, len) = match share.group {
                        HYBRID => (1, 1216),
                        P384 => (2, 97),
                        X25519 => (3, 32),
                        P256 => (4, 65),
                        _ => return Err(Error::Group),
                    };
                    if position <= last || share.key.len() != len {
                        return Err(Error::Group);
                    }
                    last = position;
                    w.word(share.group)?;
                    w.vector(share.key)?;
                }
                Ok(())
            }),
            _ => unreachable!(),
        }
    }
}
