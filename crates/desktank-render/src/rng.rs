//! A small seeded generator (`SplitMix64`) for render-only animations.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// In `[0, 1)`.
    pub(crate) fn unit(&mut self) -> f32 {
        #[allow(clippy::cast_precision_loss)] // 24 bits, exact
        let bits = (self.next() >> 40) as f32;
        bits / 16_777_216.0
    }

    pub(crate) fn range(&mut self, (lo, hi): (f32, f32)) -> f32 {
        lo + (hi - lo) * self.unit()
    }

    /// In `0..n` (`n` above 0).
    pub(crate) fn below(&mut self, n: usize) -> usize {
        let n = n.max(1) as u64;
        // The high half, scaled: unbiased enough for a few creatures.
        usize::try_from(((self.next() >> 32) * n) >> 32).unwrap_or(0)
    }
}
