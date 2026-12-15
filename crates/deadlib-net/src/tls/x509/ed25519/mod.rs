//! Ed25519 verification for TLS and X.509, RFC 8032 section 5.1.7.
//! Variable-time public operations only. Never use these for signing.
mod scalar;
#[cfg(test)]
mod tests;

#[cfg(target_arch = "x86_64")]
mod x86;
mod portable {
    use super::super::super::x25519::Field as F;
    #[cfg(test)]
    fn available() -> bool {
        true
    }
    pub(super) fn check(key: &[u8; 32], r: &[u8; 32], s: Scalar, k: Scalar) -> bool {
        compute(key, r, s, k)
    }
    include!("point.rs");
}

use super::{Certificate, Error, PublicKey, Reader};
use scalar::{reduce, scalar};

pub(super) const ALGORITHM: &[u8] = &[6, 3, 43, 101, 112]; // RFC 8410, parameters absent
impl Certificate<'_> {
    pub fn ed25519(&self, message: &[u8], signature: &[u8]) -> Result<(), Error> {
        self.key()?.ed25519(message, signature)
    }
}
impl PublicKey<'_> {
    pub(super) fn ed25519(self, message: &[u8], signature: &[u8]) -> Result<(), Error> {
        let key = raw_key(self.0)?;
        // AWS-LC tries one DER SubjectPublicKeyInfo when the BIT STRING
        // does not contain a raw 32-byte key. It consumes the first object.
        let key = if key.len() == 32 {
            key
        } else {
            raw_key(Reader(key).take(48)?)?
        };
        if verify(key, message, signature) {
            Ok(())
        } else {
            Err(Error::Signature)
        }
    }
}

fn raw_key(input: &[u8]) -> Result<&[u8], Error> {
    let mut spki = Reader(input);
    if spki.take(48)? != ALGORITHM {
        return Err(Error::Unsupported);
    }
    let key = spki.bits()?;
    spki.end()?;
    Ok(key)
}

fn verify(key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let Ok(key) = <&[u8; 32]>::try_from(key) else {
        return false;
    };
    let (blocks, tail) = signature.as_chunks::<32>();
    let ([r, s], []) = (blocks, tail) else {
        return false;
    };
    let Some(s) = scalar(s) else {
        return false;
    };
    let k = reduce(deadlib_hash::sha512_parts(&[r, key, message]));
    #[cfg(target_arch = "x86_64")]
    if let Some(ok) = x86::try_check(key, r, s, k) {
        return ok;
    }
    portable::check(key, r, s, k)
}
