//! One-shot ECDH for prime-order NIST curves.
use super::{BYTES, PUBLIC, accelerated, field, point, point::Secret};

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidKeyShare;

// An accepted private scalar. Rejection sampling must finish before the
// connection can be returned, but deriving the point can wait for I/O.
pub struct Seed(Secret);

pub struct Exchange {
    private: Secret,
    public: [u8; PUBLIC],
}
impl Exchange {
    pub fn start() -> std::io::Result<Self> {
        Self::generate(deadlib_random::try_os_seed)
    }
    pub(super) fn generate(
        fill: impl FnMut(&mut [u8; BYTES]) -> std::io::Result<()>,
    ) -> std::io::Result<Self> {
        Seed::generate(fill).map(Seed::expand)
    }
}

impl Seed {
    pub(crate) fn generate(
        mut fill: impl FnMut(&mut [u8; BYTES]) -> std::io::Result<()>,
    ) -> std::io::Result<Self> {
        let mut private = Secret([0; BYTES]);
        loop {
            fill(&mut private.0)?;
            let k = field::words(private.bytes());
            // Rejection sampling gives a uniform scalar in [1, n-1].
            // Compute both tests before branching. A short-circuit range
            // comparison can split even accepted keys into different paths.
            let nonzero = k.into_iter().fold(0, |a, b| a | b) != 0;
            let accept = nonzero & field::minus(k, field::N).1;
            // SAFETY: accept is initialized. Make only the final decision
            // observable, then check optimized code on supported targets.
            if unsafe { core::ptr::read_volatile(&accept) } {
                break;
            }
        }
        Ok(Self(private))
    }

    pub(crate) fn expand(self) -> Exchange {
        let private = self.0;
        let public = if accelerated() {
            point::generate::<true>(private.bytes()).public()
        } else {
            point::generate::<false>(private.bytes()).public()
        };
        Exchange { private, public }
    }
}

impl Exchange {
    pub fn public(&self) -> &[u8; PUBLIC] {
        &self.public
    }
    pub fn complete(self, peer: &[u8]) -> Result<Secret, InvalidKeyShare> {
        fn agree<const FAST: bool>(
            k: &[u8; BYTES],
            peer: &[u8],
        ) -> Result<Secret, InvalidKeyShare> {
            let p = point::Point::<FAST>::parse(peer).ok_or(InvalidKeyShare)?;
            Ok(Secret(p.times(k).shared()))
        }
        if accelerated() {
            agree::<true>(self.private.bytes(), peer)
        } else {
            agree::<false>(self.private.bytes(), peer)
        }
    }
}
