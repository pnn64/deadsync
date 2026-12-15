//! Public-key signature checks only. RFC 8017 sections 8 and 9.
use super::{Certificate, Error, PublicKey, Reader};
use deadlib_hash::{Sha256, Sha384, sha512};
mod arithmetic;
#[cfg(test)]
mod tests;

const RSA_ENCRYPTION: &[u8] = &[6, 9, 42, 134, 72, 134, 247, 13, 1, 1, 1, 5, 0];

// The certificate signature OID and its exact parameters are separate
// from the public key's AlgorithmIdentifier and the TLS signature scheme.
pub(super) fn certificate_scheme(algorithm: &[u8]) -> Result<u16, Error> {
    let Some(tail) = algorithm.strip_prefix(&[6, 9, 42, 134, 72, 134, 247, 13, 1, 1]) else {
        return Err(Error::Unsupported);
    };
    match tail {
        [oid @ 11..=13] | [oid @ 11..=13, 5, 0] => Ok((u16::from(*oid) - 7) << 8 | 1),
        [10, params @ ..] => {
            // RFC 4055. The configured SHA-2 schemes require an identical
            // MGF1 digest, explicit NULL parameters and a digest-sized salt.
            let mut fields = Reader(Reader(params).only(0x30)?);
            let digest = fields.take(0xa0)?;
            let id = match digest {
                [48, 13, 6, 9, 96, 134, 72, 1, 101, 3, 4, 2, id @ 1..=3, 5, 0] => *id,
                _ => return Err(Error::Unsupported),
            };
            let mgf = Reader(fields.take(0xa1)?).only(48)?;
            if mgf.strip_prefix(&[6, 9, 42, 134, 72, 134, 247, 13, 1, 1, 8]) != Some(digest)
                || fields.only(0xa2)? != [2, 1, 16 * (id + 1)]
            {
                return Err(Error::Unsupported);
            }
            Ok(0x0803 + u16::from(id))
        }
        _ => Err(Error::Unsupported),
    }
}

fn public_key(input: &[u8]) -> Result<Reader<'_>, Error> {
    let mut encoded = Reader(input);
    let mut key = Reader(encoded.take(48)?);
    if key.0.first() == Some(&48) {
        // AWS-LC also tries decoding a single SubjectPublicKeyInfo
        // inside the key bits. Its SPKI decoder consumes the first DER
        // object. This leniency applies only to the nested form.
        let algorithm = key.take(48)?;
        if algorithm != RSA_ENCRYPTION && algorithm != &RSA_ENCRYPTION[..11] {
            return Err(Error::Unsupported);
        }
        let inner = Reader(key.bits()?).only(48)?;
        key.end()?;
        return Ok(Reader(inner));
    }
    encoded.end()?;
    Ok(key)
}

impl Certificate<'_> {
    /// TLS 1.2 and X.509 allow both encodings. TLS 1.3 CertificateVerify
    /// must use server_verify, which restricts the allowed schemes.
    pub fn rsa(&self, scheme: u16, message: &[u8], signature: &[u8]) -> Result<(), Error> {
        self.key()?.rsa(scheme, message, signature)
    }
}

impl PublicKey<'_> {
    pub(super) fn rsa(self, scheme: u16, message: &[u8], signature: &[u8]) -> Result<(), Error> {
        if !matches!(scheme, 0x0401 | 0x0501 | 0x0601 | 0x0804..=0x0806) {
            return Err(Error::Unsupported);
        }
        let mut spki = Reader(self.0);
        if spki.take(48)? != RSA_ENCRYPTION {
            return Err(Error::Unsupported);
        }
        let mut key = public_key(spki.bits()?)?;
        spki.end()?;
        let modulus = key.positive()?;
        let exponent = key.positive()?;
        key.end()?;
        let bits = modulus.len() * 8 - modulus[0].leading_zeros() as usize;
        if !(2048..=8192).contains(&bits)
            || modulus[modulus.len() - 1] & 1 == 0
            || signature.len() != modulus.len()
            || signature >= modulus
            || exponent.len() > 5
        {
            return Err(Error::Signature);
        }
        let e = exponent
            .iter()
            .fold(0u64, |acc, &b| acc << 8 | u64::from(b));
        if !(3..1 << 33).contains(&e) || e & 1 == 0 {
            return Err(Error::Signature);
        }
        let mut out = [0u8; 1024];
        let block = &mut out[..modulus.len()];
        arithmetic::recover(modulus, e, signature, block);
        let valid = match scheme {
            0x0401 => pkcs1(block, 1, &Sha256::digest(message)),
            0x0501 => pkcs1(block, 2, &Sha384::digest(message)),
            0x0601 => pkcs1(block, 3, &sha512(message)),
            0x0804 => pss(block, bits, Sha256::digest, message),
            0x0805 => pss(block, bits, Sha384::digest, message),
            0x0806 => pss(block, bits, sha512, message),
            _ => unreachable!(),
        };
        if valid { Ok(()) } else { Err(Error::Signature) }
    }
}

fn pkcs1(block: &[u8], id: u8, hash: &[u8]) -> bool {
    // Match the entire EMSA block, including DigestInfo's NULL parameter.
    let len = hash.len() as u8;
    let prefix = [
        48,
        17 + len,
        48,
        13,
        6,
        9,
        96,
        134,
        72,
        1,
        101,
        3,
        4,
        2,
        id,
        5,
        0,
        4,
        len,
    ];
    let sep = block.len() - prefix.len() - hash.len() - 1;
    block[..2] == [0, 1]
        && block[2..sep].iter().all(|&b| b == 255)
        && block[sep] == 0
        && block[sep + 1..].strip_prefix(&prefix) == Some(hash)
}

fn pss<const H: usize>(
    block: &mut [u8],
    bits: usize,
    hash: fn(&[u8]) -> [u8; H],
    message: &[u8],
) -> bool {
    // emBits = modBits - 1. For a modulus with 8k+1 bits, require a
    // leading zero outside the k-byte EMSA encoding.
    let skip = block.len() - (bits - 1).div_ceil(8);
    if skip != 0 && block[0] != 0 {
        return false;
    }
    let em = &mut block[skip..];
    let mask = 255u8 >> (em.len() * 8 - (bits - 1));
    if em[0] & !mask != 0 || em[em.len() - 1] != 0xbc {
        return false;
    }
    let (db, tail) = em.split_at_mut(em.len() - H - 1);
    let mut seed = [0; 68];
    seed[..H].copy_from_slice(&tail[..H]);
    for (i, chunk) in db.chunks_mut(H).enumerate() {
        seed[H..H + 4].copy_from_slice(&(i as u32).to_be_bytes());
        let stream = hash(&seed[..H + 4]);
        for (byte, x) in chunk.iter_mut().zip(stream) {
            *byte ^= x;
        }
    }
    db[0] &= mask;
    let sep = db.len() - H - 1;
    if db[sep] != 1 || db[..sep].iter().any(|&b| b != 0) {
        return false;
    }
    let mut m = [0; 136];
    m[8..8 + H].copy_from_slice(&hash(message));
    m[8 + H..8 + 2 * H].copy_from_slice(&db[sep + 1..]);
    hash(&m[..8 + 2 * H]) == tail[..H]
}
