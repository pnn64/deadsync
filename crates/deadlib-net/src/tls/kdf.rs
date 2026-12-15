//! TLS key derivation with fixed-size digest state and caller-owned output.
//! The two supported digests are implemented in deadlib-hash.
use deadlib_hash::{Sha256, Sha384};

pub trait Digest: Clone + Default {
    type Output: AsRef<[u8]> + AsMut<[u8]>;
    const LEN: usize;
    const BLOCK: usize;
    fn absorb(&mut self, input: &[u8]);
    fn finish(self) -> Self::Output;
}

macro_rules! digest {
    ($hash:ty, $len:literal, $block:literal) => {
        impl Digest for $hash {
            type Output = [u8; $len];
            const LEN: usize = $len;
            const BLOCK: usize = $block;
            #[inline]
            fn absorb(&mut self, input: &[u8]) {
                self.update(input);
            }
            #[inline]
            fn finish(self) -> Self::Output {
                self.finalize()
            }
        }
    };
}
digest!(Sha256, 32, 64);
digest!(Sha384, 48, 128);

// Make the overwrite observable even when the object immediately expires.
// This does not guarantee erasure of compiler-generated copies.
pub(super) fn wipe(bytes: &mut [u8]) {
    let (chunks, rest) = bytes.as_chunks_mut::<16>();
    for chunk in chunks {
        // SAFETY: the initialized chunk has exclusive access.
        unsafe {
            core::ptr::write_volatile(chunk, [0; 16]);
        }
    }
    for byte in rest {
        // SAFETY: the remainder is also exclusively borrowed.
        unsafe {
            core::ptr::write_volatile(byte, 0);
        }
    }
}

pub struct Hmac<H: Digest> {
    inner: H,
    outer: H,
}

impl<H: Digest> Drop for Hmac<H> {
    fn drop(&mut self) {
        // SAFETY: the two digest types are plain values. Replace the
        // key-dependent chaining states before releasing their storage.
        unsafe {
            core::ptr::write_volatile(&mut self.inner, H::default());
            core::ptr::write_volatile(&mut self.outer, H::default());
        }
    }
}

impl<H: Digest> Hmac<H> {
    pub fn new(key: &[u8]) -> Self {
        let mut block = [0u8; 128];
        let pad = &mut block[..H::BLOCK];
        if key.len() > pad.len() {
            let mut hash = H::default();
            hash.absorb(key);
            let mut digest = hash.finish();
            pad[..H::LEN].copy_from_slice(digest.as_ref());
            wipe(digest.as_mut());
        } else {
            pad[..key.len()].copy_from_slice(key);
        }
        let mut inner = H::default();
        let mut outer = H::default();
        for b in &mut *pad {
            *b ^= 0x36;
        }
        inner.absorb(pad);
        for b in &mut *pad {
            *b ^= 0x36 ^ 0x5c;
        }
        outer.absorb(pad);
        wipe(pad);
        Self { inner, outer }
    }

    pub fn sign(&self, parts: &[&[u8]]) -> H::Output {
        self.concat(&[], parts, &[])
    }

    fn concat(&self, first: &[u8], parts: &[&[u8]], last: &[u8]) -> H::Output {
        let mut inner = self.inner.clone();
        if !first.is_empty() {
            inner.absorb(first);
        }
        for part in parts {
            inner.absorb(part);
        }
        if !last.is_empty() {
            inner.absorb(last);
        }
        let mut result = inner.finish();
        let mut outer = self.outer.clone();
        outer.absorb(result.as_ref());
        wipe(result.as_mut());
        outer.finish()
    }

    /// TLS 1.2 P_hash, RFC 5246 section 5.
    pub fn prf(&self, label: &[u8], seed: &[u8], out: &mut [u8]) {
        let mut a = self.sign(&[label, seed]);
        for (i, dst) in out.chunks_mut(H::LEN).enumerate() {
            if i != 0 {
                a = self.sign(&[a.as_ref()]);
            }
            let mut term = self.sign(&[a.as_ref(), label, seed]);
            dst.copy_from_slice(&term.as_ref()[..dst.len()]);
            wipe(term.as_mut());
        }
        wipe(a.as_mut());
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct LengthError;

pub struct Hkdf<H: Digest>(Hmac<H>);
impl<H: Digest> Hkdf<H> {
    /// RFC 5869 section 2.2. An empty HMAC key and an all-zero
    /// HashLen key produce the same block after zero padding.
    pub fn extract(salt: Option<&[u8]>, ikm: &[u8]) -> Self {
        let mut prk = Hmac::<H>::new(salt.unwrap_or_default()).sign(&[ikm]);
        let result = Self(Hmac::new(prk.as_ref()));
        wipe(prk.as_mut());
        result
    }

    pub fn from_secret(prk: &H::Output) -> Self {
        Self(Hmac::new(prk.as_ref()))
    }

    /// RFC 5869 section 2.3. All preceding blocks except the last are
    /// full length, so the output itself can supply T(i-1).
    pub fn expand(&self, info: &[&[u8]], out: &mut [u8]) -> Result<(), LengthError> {
        if out.len() > 255 * H::LEN {
            return Err(LengthError);
        }
        let mut prev: &[u8] = &[];
        for (i, dst) in out.chunks_mut(H::LEN).enumerate() {
            let mut block = self.0.concat(prev, info, &[(i + 1) as u8]);
            dst.copy_from_slice(&block.as_ref()[..dst.len()]);
            wipe(block.as_mut());
            prev = dst;
        }
        Ok(())
    }

    /// TLS 1.3 HKDF-Expand-Label, RFC 8446 section 7.1.
    pub fn expand_label(
        &self,
        label: &[u8],
        context: &[u8],
        out: &mut [u8],
    ) -> Result<(), LengthError> {
        if label.is_empty() || label.len() > 249 || context.len() > 255 {
            return Err(LengthError);
        }
        let length = u16::try_from(out.len())
            .map_err(|_| LengthError)?
            .to_be_bytes();
        self.expand(
            &[
                &length,
                &[(label.len() + 6) as u8],
                b"tls13 ",
                label,
                &[context.len() as u8],
                context,
            ],
            out,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes<const N: usize>(s: &str) -> [u8; N] {
        assert_eq!(s.len(), 2 * N);
        core::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
    }

    #[test]
    fn rfc4231_case_one() {
        let key = [0x0b; 20];
        let msg: &[&[u8]] = &[b"Hi ", b"There"];
        assert_eq!(
            Hmac::<Sha256>::new(&key).sign(msg),
            bytes("b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7")
        );
        assert_eq!(
            Hmac::<Sha384>::new(&key).sign(msg),
            bytes(
                "afd03944d84895626b0825f4ab46907f15f9dadbe4101ec682aa034c7cebc59cfaea9ea9076ede7f4af152e8b2fa9cb6"
            )
        );
    }

    #[test]
    fn rfc5869_case_one() {
        let salt = bytes::<13>("000102030405060708090a0b0c");
        let info = bytes::<10>("f0f1f2f3f4f5f6f7f8f9");
        let mut out = [0; 42];
        Hkdf::<Sha256>::extract(Some(&salt), &[0x0b; 22])
            .expand(&[&info], &mut out)
            .unwrap();
        assert_eq!(
            out,
            bytes(
                "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
            )
        );
    }

    #[test]
    fn rfc8448_server_handshake_keys() {
        let empty = Sha256::digest(&[]);
        let mut derived = [0; 32];
        Hkdf::<Sha256>::extract(None, &[0; 32])
            .expand_label(b"derived", &empty, &mut derived)
            .unwrap();
        assert_eq!(
            derived,
            bytes("6f2615a108c702c5678f54fc9dbab69716c076189c48250cebeac3576c3611ba")
        );
        let ikm = bytes::<32>("8bd4054fb55b9d63fdfbacf9f04b9f0d35e6d63f537563efd46272900f89492d");
        let transcript =
            bytes::<32>("860c06edc07858ee8e78f0e7428c58edd6b43f2ca3e6e95f02ed063cf0e1cad8");
        let mut traffic = [0; 32];
        Hkdf::<Sha256>::extract(Some(&derived), &ikm)
            .expand_label(b"s hs traffic", &transcript, &mut traffic)
            .unwrap();
        assert_eq!(
            traffic,
            bytes("b67b7d690cc16c4e75e54213cb2d37b4e9c912bcded9105d42befd59d391ad38")
        );
        let keys = Hkdf::<Sha256>::from_secret(&traffic);
        let mut key = [0; 16];
        let mut iv = [0; 12];
        keys.expand_label(b"key", &[], &mut key).unwrap();
        keys.expand_label(b"iv", &[], &mut iv).unwrap();
        assert_eq!(key, bytes("3fce516009c21727d0f2e4e86ee403bc"));
        assert_eq!(iv, bytes("5d313eb2671276ee13000b30"));
    }

    #[test]
    fn rejects_invalid_lengths_before_writing() {
        let k = Hkdf::<Sha384>::extract(None, &[]);
        let mut buf = [0xaa; 255 * 48 + 1];
        assert_eq!(k.expand(&[], &mut buf), Err(LengthError));
        for (label, ctx) in [(&[][..], &[][..]), (&[0; 250], &[]), (b"iv", &[0; 256])] {
            assert_eq!(k.expand_label(label, ctx, &mut buf[..12]), Err(LengthError));
        }
        assert_eq!(buf, [0xaa; 255 * 48 + 1]);
        k.expand_label(&[0; 249], &[0; 255], &mut buf[..12])
            .unwrap();
        k.expand(&[], &mut []).unwrap();
    }

    #[test]
    fn tls12_multiblock_key_material() {
        // Independently computed using Python hmac.digest and RFC 5246 P_hash.
        let key = b"deadsync test secret";
        let seed = core::array::from_fn::<_, 64, _>(|i| i as u8);
        let mut out = [0; 88];
        Hmac::<Sha256>::new(key).prf(b"key expansion", &seed, &mut out);
        assert_eq!(
            out,
            bytes(
                "5f386b8ba24ec2a3816e96279df15d33bc645618c78a0e30955f6d6d45430bf8d443b5a4a0b9c5660ea86b7191cea2f9f28c9613ea745d72a055f2f116f1d43b470bb5199ef8c94935765fb07756ce37742928ace8f9a546"
            )
        );
        Hmac::<Sha384>::new(key).prf(b"key expansion", &seed, &mut out);
        assert_eq!(
            out,
            bytes(
                "f51fcfbc3d2de6cce4aa3c551f2c1571bf9d58826eaa4f0a498facb6215a70d2ff83966e974b88a0c8675737c8a455fbc21632e2e43ddcf66e878eac5b1c44e62915b8870eeb30e6aa7c2bb533ec31329f9619db2231495f"
            )
        );
    }
}
