//! The seed a case reads and the stream of choices it draws from that seed, in the form of the sealed
//! invariant file: a case derives its whole workload from `TOD_SEED` and a label of its own.

/// `TOD_SEED` as a decimal unsigned 64-bit value, 0 when unset. A case reads it first, so a set value that does
/// not parse fails every case that reads it.
pub fn tod_seed() -> u64 {
    let text = std::env::var_os("TOD_SEED");
    let text = text.as_ref().map(|text| text.to_string_lossy());
    parse_seed(text.as_deref())
        .unwrap_or_else(|| panic!("TOD_SEED={text:?} is not a decimal unsigned 64-bit value"))
}

/// The seed a value of `TOD_SEED` names: 0 for an unset value, the number for ASCII decimal digits that fit
/// in a `u64`, and `None` for any other text.
pub fn parse_seed(text: Option<&str>) -> Option<u64> {
    let Some(text) = text else {
        return Some(0);
    };
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    text.parse::<u64>().ok().filter(|_| digits)
}

/// A case's own stream of choices: SplitMix64 over the seed and the case's label. Every step wraps.
pub struct Stream {
    state: u64,
}

impl Stream {
    /// The stream of `seed` under `label`, the label folded in by FNV-1a.
    pub fn new(seed: u64, label: &str) -> Self {
        let label = label.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        Self {
            state: seed ^ label,
        }
    }

    pub fn draw(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// A value in `low..=high`, from one draw. The full range `0..=u64::MAX` returns the draw itself.
    pub fn between(&mut self, low: u64, high: u64) -> u64 {
        assert!(low <= high, "the range {low}..={high} is inverted");
        let draw = self.draw();
        match (high - low).checked_add(1) {
            Some(span) => low + draw % span,
            None => draw,
        }
    }

    /// An index below `len`, from one draw.
    #[track_caller]
    pub fn index(&mut self, len: usize) -> usize {
        assert!(len > 0, "an index below 0 was drawn");
        (self.draw() % len as u64) as usize
    }

    /// `true` or `false`, from one draw.
    pub fn chance(&mut self) -> bool {
        self.draw() >> 63 == 1
    }

    /// A Fisher-Yates shuffle of `items`, one draw a swap.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for last in (1..items.len()).rev() {
            let other = self.index(last + 1);
            items.swap(last, other);
        }
    }
}
