use std::sync::LazyLock;

/// 16.16 sine of an angle in 2048ths of a turn.
pub fn sin(angle: i32) -> i32 {
    TRIG[(angle & 0x7ff) as usize].0
}

/// 16.16 cosine of an angle in 2048ths of a turn.
pub fn cos(angle: i32) -> i32 {
    TRIG[(angle & 0x7ff) as usize].1
}

static TRIG: LazyLock<[(i32, i32); 2048]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let a = i as f64 * 0.0030679615;
        ((a.sin() * 65536.0) as i32, (a.cos() * 65536.0) as i32)
    })
});

const fn reciprocals<const N: usize>(one: i32) -> [i32; N] {
    let mut table = [0; N];
    let mut i = 1;
    while i < N {
        table[i] = one / i as i32;
        i += 1;
    }
    table
}

/// 1.15 reciprocals of span lengths.
pub(crate) static SPAN_RECIPROCAL: [i32; 512] = reciprocals(32768);
/// 1.16 reciprocals of depth differences.
pub(crate) static DEPTH_RECIPROCAL: [i32; 2048] = reciprocals(65536);

/// A rotation by one table angle.
#[derive(Clone, Copy)]
pub(crate) struct Turn {
    pub sin: i32,
    pub cos: i32,
}

impl Turn {
    pub fn new(angle: i32) -> Self {
        Turn { sin: sin(angle), cos: cos(angle) }
    }

    /// Returns (`a` cos + `b` sin, `b` cos - `a` sin).
    #[inline(always)]
    pub fn apply(self, a: i32, b: i32) -> (i32, i32) {
        let (sin, cos) = (self.sin, self.cos);
        (
            b.wrapping_mul(sin).wrapping_add(a.wrapping_mul(cos)) >> 16,
            b.wrapping_mul(cos).wrapping_sub(a.wrapping_mul(sin)) >> 16,
        )
    }
}

/// Integer division that yields 0 for a zero divisor, like `(a / b) | 0`.
#[inline(always)]
pub(crate) fn div(a: i32, b: i32) -> i32 {
    if b == 0 { 0 } else { a.wrapping_div(b) }
}
