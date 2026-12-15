//! Single-use X25519 exchanges for TLS 1.2 and 1.3. RFC 7748 sections 5-6.
mod field;
mod fixed;
pub(super) use field::Field;
#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidKeyShare;

pub struct Secret([u8; 32]);
impl Secret {
    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        // SAFETY: this is an exclusive, initialized array. Wipe the owned
        // bytes even on error. Compiler-created temporaries may still exist.
        unsafe { core::ptr::write_volatile(&mut self.0, [0; 32]) };
    }
}

pub(super) struct Seed(Secret);

pub struct Exchange {
    private: Secret,
    public: [u8; 32],
}

impl Exchange {
    pub fn start() -> std::io::Result<Self> {
        Self::generate(deadlib_random::try_os_seed)
    }
    fn generate(fill: impl FnOnce(&mut [u8; 32]) -> std::io::Result<()>) -> std::io::Result<Self> {
        Seed::generate(fill).map(Seed::expand)
    }
}

impl Seed {
    pub(super) fn generate(
        fill: impl FnOnce(&mut [u8; 32]) -> std::io::Result<()>,
    ) -> std::io::Result<Self> {
        let mut private = Secret([0; 32]);
        fill(&mut private.0)?;
        private.0[0] &= 248;
        private.0[31] = (private.0[31] & 127) | 64;
        Ok(Self(private))
    }
    pub(super) fn expand(self) -> Exchange {
        let private = self.0;
        let public = fixed::public(private.bytes());
        Exchange { private, public }
    }
}

impl Exchange {
    pub fn public(&self) -> &[u8; 32] {
        &self.public
    }

    pub fn complete(self, peer: &[u8]) -> Result<Secret, InvalidKeyShare> {
        let bytes = peer.try_into().map_err(|_| InvalidKeyShare)?;
        let u = Field::decode(bytes);
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("bmi2") {
            // SAFETY: checked BMI2 above.
            return agreed(unsafe { ladder_bmi(self.private.bytes(), u) });
        }
        agreed(ladder::<false>(self.private.bytes(), u))
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "bmi2")]
fn ladder_bmi(scalar: &[u8; 32], u: Field) -> [u8; 32] {
    ladder::<false>(scalar, u)
}
fn agreed(shared: [u8; 32]) -> Result<Secret, InvalidKeyShare> {
    let shared = Secret(shared);
    let nonzero = shared.0.iter().fold(0u8, |a, b| a | b);
    if nonzero == 0 {
        return Err(InvalidKeyShare);
    }
    Ok(shared)
}

// One fixed sequence of field operations per bit. Only BASE is public
// and selects the specialization for generating the local share.
#[inline(always)]
fn ladder<const BASE: bool>(scalar: &[u8; 32], u: Field) -> [u8; 32] {
    let (mut x, mut z) = (Field::ONE, Field::ZERO);
    let (mut y, mut w) = (u, Field::ONE);
    let mut previous = 0;
    for i in (0..255).rev() {
        let bit = (scalar[i / 8] >> (i % 8)) & 1;
        // Hide the all-ones/zero range from transforms that can turn an
        // XOR swap into secret-dependent control flow. Check code generation
        // on each target before enabling this in a production TLS client.
        let mask = 0u64.wrapping_sub((previous ^ bit) as u64);
        // SAFETY: mask is a live, aligned local value.
        let mask = unsafe { core::ptr::read_volatile(&mask) };
        Field::swap(&mut x, &mut y, mask);
        Field::swap(&mut z, &mut w, mask);
        previous = bit;
        let a = x.add(z);
        let b = x.sub(z);
        let da = y.sub(w).mul(a);
        let cb = y.add(w).mul(b);
        let aa = a.square();
        let bb = b.square();
        let e = aa.sub(bb);
        x = aa.mul(bb);
        z = e.mul(aa.add(e.scale(121665)));
        y = da.add(cb).square();
        let diff = da.sub(cb).square();
        w = if BASE { diff.scale(9) } else { diff.mul(u) };
    }
    // Clamping clears bit zero, so the final conditional swap is a no-op.
    x.mul(z.invert()).encode()
}
