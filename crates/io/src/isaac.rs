/// The ISAAC stream that masks packet opcodes.
#[derive(Clone)]
pub struct Isaac {
    count: usize,
    rsl: [u32; 256],
    mem: [u32; 256],
    a: u32,
    b: u32,
    c: u32,
}

fn mix(s: &mut [u32; 8]) {
    const SHIFTS: [(bool, u32); 8] = [(true, 11), (false, 2), (true, 8), (false, 16), (true, 10), (false, 4), (true, 8), (false, 9)];
    for (i, (left, n)) in SHIFTS.into_iter().enumerate() {
        let next = s[(i + 1) & 7];
        s[i] ^= if left { next << n } else { next >> n };
        s[(i + 3) & 7] = s[(i + 3) & 7].wrapping_add(s[i]);
        s[(i + 1) & 7] = next.wrapping_add(s[(i + 2) & 7]);
    }
}

impl Isaac {
    pub fn new(seed: &[u32]) -> Self {
        let mut this = Isaac { count: 256, rsl: [0; 256], mem: [0; 256], a: 0, b: 0, c: 0 };
        this.rsl[..seed.len()].copy_from_slice(seed);
        let mut s = [0x9e37_79b9u32; 8];
        for _ in 0..4 {
            mix(&mut s);
        }
        for pass in 0..2 {
            for i in (0..256).step_by(8) {
                for (j, v) in s.iter_mut().enumerate() {
                    *v = v.wrapping_add(if pass == 0 { this.rsl[i + j] } else { this.mem[i + j] });
                }
                mix(&mut s);
                this.mem[i..i + 8].copy_from_slice(&s);
            }
        }
        this.generate();
        this
    }

    fn generate(&mut self) {
        self.c = self.c.wrapping_add(1);
        self.b = self.b.wrapping_add(self.c);
        for i in 0..256 {
            let x = self.mem[i];
            self.a ^= match i & 3 {
                0 => self.a << 13,
                1 => self.a >> 6,
                2 => self.a << 2,
                _ => self.a >> 16,
            };
            self.a = self.a.wrapping_add(self.mem[(i + 128) & 0xff]);
            let y = self.mem[(x >> 2) as usize & 0xff].wrapping_add(self.a).wrapping_add(self.b);
            self.mem[i] = y;
            self.b = self.mem[(y >> 10) as usize & 0xff].wrapping_add(x);
            self.rsl[i] = self.b;
        }
    }

    /// The value that `next_u32` will return.
    #[inline]
    pub fn peek(&self) -> u32 {
        self.rsl[self.count - 1]
    }

    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        let value = self.peek();
        self.count -= 1;
        if self.count == 0 {
            self.generate();
            self.count = 256;
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// First words of Bob Jenkins' reference `randvect.txt` (all-zero seed). His listing starts at
    /// the end of the second batch, because the reference program discards the first.
    #[test]
    fn reference_vector() {
        let mut isaac = Isaac::new(&[0; 256]);
        let first: Vec<u32> = (0..512).map(|_| isaac.next_u32()).collect();
        let batch: Vec<u32> = first[256..].iter().rev().copied().collect();
        assert_eq!(batch[..4], [0xf650_e4c8, 0xe448_e96d, 0x98db_2fb4, 0xf5fa_d54f]);
    }
}
