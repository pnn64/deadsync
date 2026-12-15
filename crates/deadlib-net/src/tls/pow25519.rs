// Shared exponentiation for fields modulo 2^255 - 19. The including
// module supplies the field type as F and its square and mul methods.
impl F {
    fn squares(mut self, n: usize) -> Self {
        for _ in 0..n {
            self = self.square();
        }
        self
    }

    // Raise to p-2. Each xN below is z^(2^N-1). Zero maps to zero,
    // allowing the caller to reject an all-zero result after the ladder.
    pub(crate) fn invert(self) -> Self {
        let (x250, z11) = self.chain();
        x250.squares(5).mul(z11)
    }

    // Ed25519 square-root recovery needs z^((p-5)/8) = z^(2^252-3).
    #[allow(dead_code)]
    pub(crate) fn pow2523(self) -> Self {
        self.chain().0.squares(2).mul(self)
    }

    #[inline]
    fn chain(self) -> (Self, Self) {
        let z2 = self.square();
        let z9 = z2.squares(2).mul(self);
        let z11 = z9.mul(z2);
        let x5 = z11.square().mul(z9);
        let x10 = x5.squares(5).mul(x5);
        let x20 = x10.squares(10).mul(x10);
        let x40 = x20.squares(20).mul(x20);
        let x50 = x40.squares(10).mul(x10);
        let x100 = x50.squares(50).mul(x50);
        let x200 = x100.squares(100).mul(x100);
        let x250 = x200.squares(50).mul(x50);
        (x250, z11)
    }
}
