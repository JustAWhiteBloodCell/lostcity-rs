use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bzip2Error(&'static str);

impl fmt::Display for Bzip2Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "bad bzip2 data: {}", self.0)
    }
}
impl std::error::Error for Bzip2Error {}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    have: u32,
}

impl Bits<'_> {
    fn get(&mut self, n: u32) -> Result<u32, Bzip2Error> {
        while self.have < n {
            let byte = *self.data.get(self.pos).ok_or(Bzip2Error("truncated"))?;
            self.pos += 1;
            self.acc = self.acc << 8 | byte as u64;
            self.have += 8;
        }
        self.have -= n;
        Ok((self.acc >> self.have) as u32 & ((1u64 << n) - 1) as u32)
    }

    fn bit(&mut self) -> Result<bool, Bzip2Error> {
        Ok(self.get(1)? == 1)
    }
}

/// Canonical Huffman table for one selector group.
struct Huffman {
    limit: [i32; 21],
    base: [i32; 21],
    perm: Vec<u16>,
    min: u32,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Self {
        let mut count = [0i32; 22];
        for &l in lengths {
            count[l as usize] += 1;
        }
        let mut perm = Vec::with_capacity(lengths.len());
        for len in 1..=20 {
            perm.extend((0..lengths.len() as u16).filter(|&s| lengths[s as usize] == len));
        }
        let (mut limit, mut base) = ([-1; 21], [0; 21]);
        let (mut code, mut index) = (0, 0);
        for len in 1..=20 {
            base[len] = index - code;
            code += count[len];
            index += count[len];
            limit[len] = code - 1;
            code <<= 1;
        }
        let min = lengths.iter().copied().min().unwrap_or(1) as u32;
        Huffman { limit, base, perm, min }
    }

    fn read(&self, bits: &mut Bits) -> Result<u16, Bzip2Error> {
        let mut len = self.min;
        let mut code = bits.get(len)? as i32;
        while code > self.limit[len as usize] {
            len += 1;
            if len > 20 {
                return Err(Bzip2Error("bad code"));
            }
            code = code << 1 | bits.get(1)? as i32;
        }
        self.perm.get((code + self.base[len as usize]) as usize).copied().ok_or(Bzip2Error("bad symbol"))
    }
}

/// Decompresses bzip2 data whose four-byte `BZh1` header was stripped, which is how archives store it.
pub fn bunzip2(data: &[u8], size_hint: usize) -> Result<Vec<u8>, Bzip2Error> {
    const BLOCK: usize = 100_000;
    let mut bits = Bits { data, pos: 0, acc: 0, have: 0 };
    let mut out = Vec::with_capacity(size_hint);
    let mut tt: Vec<u32> = Vec::new();
    loop {
        match (bits.get(24)?, bits.get(24)?) {
            (0x314159, 0x265359) => {}
            (0x177245, 0x385090) => return Ok(out),
            _ => return Err(Bzip2Error("bad block magic")),
        }
        bits.get(32)?; // block checksum: archives are already covered by a CRC-32
        if bits.bit()? {
            return Err(Bzip2Error("randomised block"));
        }
        let origin = bits.get(24)? as usize;

        let mut symbols = Vec::new();
        let used = bits.get(16)?;
        for i in 0..16 {
            if used >> (15 - i) & 1 == 1 {
                let row = bits.get(16)?;
                symbols.extend((0..16).filter(|j| row >> (15 - j) & 1 == 1).map(|j| (i * 16 + j) as u8));
            }
        }
        if symbols.is_empty() {
            return Err(Bzip2Error("no symbols"));
        }
        let alphabet = symbols.len() + 2;

        let groups = bits.get(3)? as usize;
        let selector_count = bits.get(15)? as usize;
        if !(2..=6).contains(&groups) || selector_count == 0 {
            return Err(Bzip2Error("bad tables"));
        }
        let mut order: Vec<u8> = (0..groups as u8).collect();
        let mut selectors = Vec::with_capacity(selector_count);
        for _ in 0..selector_count {
            let mut j = 0;
            while bits.bit()? {
                j += 1;
                if j >= groups {
                    return Err(Bzip2Error("bad selector"));
                }
            }
            order[..=j].rotate_right(1);
            selectors.push(order[0]);
        }
        let mut tables = Vec::with_capacity(groups);
        for _ in 0..groups {
            let mut len = bits.get(5)?;
            let mut lengths = Vec::with_capacity(alphabet);
            for _ in 0..alphabet {
                loop {
                    if !(1..=20).contains(&len) {
                        return Err(Bzip2Error("bad code length"));
                    }
                    if !bits.bit()? {
                        break;
                    }
                    len = if bits.bit()? { len - 1 } else { len + 1 };
                }
                lengths.push(len as u8);
            }
            tables.push(Huffman::new(&lengths));
        }

        // Move-to-front and run-length stage.
        tt.clear();
        let mut counts = [0u32; 256];
        let end = (alphabet - 1) as u16;
        let (mut run, mut weight) = (0usize, 1usize);
        'block: for &selector in &selectors {
            let table = &tables[selector as usize];
            for _ in 0..50 {
                let sym = table.read(&mut bits)?;
                if sym <= 1 {
                    run += weight << sym;
                    weight <<= 1;
                    if run > BLOCK * 9 {
                        return Err(Bzip2Error("run too long"));
                    }
                    continue;
                }
                if run > 0 {
                    counts[symbols[0] as usize] += run as u32;
                    tt.resize(tt.len() + run, symbols[0] as u32);
                    (run, weight) = (0, 1);
                }
                if tt.len() > BLOCK * 9 {
                    return Err(Bzip2Error("block too long"));
                }
                if sym == end {
                    break 'block;
                }
                symbols[..sym as usize].rotate_right(1);
                counts[symbols[0] as usize] += 1;
                tt.push(symbols[0] as u32);
            }
        }
        if origin >= tt.len() {
            return Err(Bzip2Error("bad origin"));
        }

        // Inverse Burrows-Wheeler: the successor index goes in the high 24 bits.
        let mut sum = 0;
        for c in &mut counts {
            sum += std::mem::replace(c, sum);
        }
        for i in 0..tt.len() {
            let b = (tt[i] & 0xff) as usize;
            tt[counts[b] as usize] |= (i as u32) << 8;
            counts[b] += 1;
        }

        // Final run-length stage: four equal bytes are followed by a repeat count.
        let mut at = tt[origin] >> 8;
        let (mut last, mut same) = (None, 0);
        for _ in 0..tt.len() {
            let entry = tt[at as usize];
            let b = entry as u8;
            at = entry >> 8;
            if same == 4 {
                out.resize(out.len() + b as usize, last.unwrap_or(0));
                (last, same) = (None, 0);
                continue;
            }
            same = if last == Some(b) { same + 1 } else { 1 };
            last = Some(b);
            out.push(b);
        }
    }
}
