use crate::Isaac;
use num_bigint::BigUint;

/// Big-endian reader over a borrowed packet.
///
/// Reading past the end returns zero and sets [`Reader::overrun`] instead of panicking, so decoders
/// stay branch-light and a malformed packet is caught by one check when it has been handled.
#[derive(Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pub pos: usize,
    bitpos: usize,
    overrun: bool,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0, bitpos: 0, overrun: false }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Whether any read so far went past the end.
    pub fn overrun(&self) -> bool {
        self.overrun
    }

    #[inline]
    fn take<const N: usize>(&mut self) -> [u8; N] {
        match self.data.get(self.pos..).and_then(|d| d.first_chunk::<N>()) {
            Some(chunk) => {
                self.pos += N;
                *chunk
            }
            None => {
                self.overrun = true;
                self.pos = self.data.len();
                [0; N]
            }
        }
    }

    #[inline]
    pub fn g1(&mut self) -> i32 {
        self.take::<1>()[0] as i32
    }
    #[inline]
    pub fn g1b(&mut self) -> i32 {
        self.take::<1>()[0] as i8 as i32
    }
    #[inline]
    pub fn g2(&mut self) -> i32 {
        u16::from_be_bytes(self.take()) as i32
    }
    /// The next number of two bytes, without reading on.
    #[inline]
    pub fn peek2(&self) -> i32 {
        Reader { ..*self }.g2()
    }
    #[inline]
    pub fn g2b(&mut self) -> i32 {
        i16::from_be_bytes(self.take()) as i32
    }
    /// `g2`, with 65535 meaning "none" (-1).
    #[inline]
    pub fn g2_opt(&mut self) -> i32 {
        match self.g2() {
            0xffff => -1,
            v => v,
        }
    }
    #[inline]
    pub fn g3(&mut self) -> i32 {
        let [a, b, c] = self.take();
        i32::from_be_bytes([0, a, b, c])
    }
    #[inline]
    pub fn g4(&mut self) -> i32 {
        i32::from_be_bytes(self.take())
    }
    #[inline]
    pub fn g8(&mut self) -> i64 {
        i64::from_be_bytes(self.take())
    }

    fn peek(&self) -> u8 {
        self.data.get(self.pos).copied().unwrap_or(0)
    }

    /// Signed smart: -64..=63 in one byte, -16384..=16383 in two.
    #[inline]
    pub fn gsmart(&mut self) -> i32 {
        if self.peek() < 0x80 { self.g1() - 0x40 } else { self.g2() - 0xc000 }
    }

    /// Unsigned smart: 0..=127 in one byte, 0..=32767 in two.
    #[inline]
    pub fn gsmarts(&mut self) -> i32 {
        if self.peek() < 0x80 { self.g1() } else { self.g2() - 0x8000 }
    }

    /// A newline-terminated Latin-1 string.
    pub fn gstr(&mut self) -> String {
        let rest = self.data.get(self.pos..).unwrap_or(&[]);
        let end = rest.iter().position(|&b| b == 10).unwrap_or_else(|| {
            self.overrun = true;
            rest.len()
        });
        self.pos = (self.pos + end + 1).min(self.data.len());
        rest[..end].iter().map(|&b| b as char).collect()
    }

    pub fn gdata(&mut self, len: usize) -> &'a [u8] {
        match self.data.get(self.pos..self.pos + len) {
            Some(s) => {
                self.pos += len;
                s
            }
            None => {
                self.overrun = true;
                self.pos = self.data.len();
                &[]
            }
        }
    }

    pub fn skip(&mut self, n: usize) {
        self.gdata(n);
    }

    pub fn bits_start(&mut self) {
        self.bitpos = self.pos << 3;
    }

    pub fn bits_end(&mut self) {
        self.pos = (self.bitpos + 7) >> 3;
    }

    pub fn bitpos(&self) -> usize {
        self.bitpos
    }

    /// Reads up to 25 bits.
    #[inline]
    pub fn gbit(&mut self, n: usize) -> i32 {
        debug_assert!(n <= 25);
        let word = self.peek_bits();
        self.bitpos += n;
        self.overrun |= self.bitpos > self.data.len() << 3;
        (word >> (32 - n)) as i32
    }

    /// The next 25 bits or more, from the top down, and then zeros.
    #[inline]
    pub fn peek_bits(&self) -> u32 {
        let byte = self.bitpos >> 3;
        let word = match self.data.get(byte..).and_then(|d| d.first_chunk::<4>()) {
            Some(chunk) => u32::from_be_bytes(*chunk),
            None => {
                let mut tail = [0; 4];
                for (dst, src) in tail.iter_mut().zip(self.data.get(byte..).unwrap_or(&[])) {
                    *dst = *src;
                }
                u32::from_be_bytes(tail)
            }
        };
        word << (self.bitpos & 7)
    }
}

/// Outgoing buffer. Opcodes are masked once a cipher is set.
#[derive(Default)]
pub struct Writer {
    pub data: Vec<u8>,
    pub cipher: Option<Box<Isaac>>,
}

impl Writer {
    pub fn op(&mut self, opcode: u8) {
        let mask = self.cipher.as_mut().map_or(0, |c| c.next_u32() as u8);
        self.data.push(opcode.wrapping_add(mask));
    }
    // Values are truncated to the field width, as the original client does.
    pub fn p1(&mut self, v: i32) {
        self.data.push(v as u8);
    }
    pub fn p2(&mut self, v: i32) {
        self.data.extend((v as u16).to_be_bytes());
    }
    pub fn p3(&mut self, v: i32) {
        self.data.extend(&v.to_be_bytes()[1..]);
    }
    pub fn p4(&mut self, v: i32) {
        self.data.extend(v.to_be_bytes());
    }
    pub fn p8(&mut self, v: i64) {
        self.data.extend(v.to_be_bytes());
    }
    pub fn pstr(&mut self, s: &str) {
        self.data.extend(s.chars().map(|c| if c != '\n' && (c as u32) < 256 { c as u8 } else { b'?' }));
        self.data.push(10);
    }

    /// Writes a one-byte length followed by whatever `body` writes.
    pub fn sized(&mut self, body: impl FnOnce(&mut Self)) {
        let at = self.data.len();
        self.data.push(0);
        body(self);
        self.data[at] = (self.data.len() - at - 1) as u8;
    }
}

/// Raw RSA over `plain`, as the login block uses it, encoded like Java's `BigInteger.toByteArray`.
pub fn rsa_encrypt(plain: &[u8], exponent: &str, modulus: &str) -> Option<Vec<u8>> {
    let exponent = BigUint::parse_bytes(exponent.as_bytes(), 10)?;
    let modulus = BigUint::parse_bytes(modulus.as_bytes(), 10)?;
    let mut out = BigUint::from_bytes_be(plain).modpow(&exponent, &modulus).to_bytes_be();
    if out[0] & 0x80 != 0 {
        out.insert(0, 0);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut w = Writer::default();
        w.p1(-1);
        w.p2(0x1234);
        w.p3(0xabcdef);
        w.p4(-5);
        w.p8(-6);
        w.pstr("h£i");
        w.sized(|w| w.p2(7));
        let mut r = Reader::new(&w.data);
        assert_eq!((r.g1(), r.g2(), r.g3(), r.g4(), r.g8()), (255, 0x1234, 0xabcdef, -5, -6));
        assert_eq!(r.gstr(), "h£i");
        assert_eq!((r.g1(), r.g2()), (2, 7));
        assert!(!r.overrun() && r.remaining() == 0);
        assert_eq!(r.g4(), 0);
        assert!(r.overrun());
    }

    #[test]
    fn bits_match_a_naive_reader() {
        let data: Vec<u8> = (0..64u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let bit = |i: usize| (data[i >> 3] >> (7 - (i & 7)) & 1) as i32;
        let mut r = Reader::new(&data);
        r.bits_start();
        let mut at = 0;
        for n in (1..=25).chain([1, 2, 3, 7, 11, 14, 5, 5, 1]) {
            let want = (at..at + n).fold(0, |v, i| v << 1 | bit(i));
            assert_eq!(r.gbit(n), want, "{n} bits at {at}");
            at += n;
        }
        assert!(!r.overrun());
        for _ in 0..10 {
            r.gbit(25);
        }
        assert!(r.overrun());
    }

    #[test]
    fn smarts() {
        let mut r = Reader::new(&[0x40, 0x7f, 0x80, 0x80, 0xc0, 0x00]);
        assert_eq!((r.gsmart(), r.gsmarts(), r.gsmarts(), r.gsmart()), (0, 127, 128, 0));
    }

    #[test]
    fn rsa_small() {
        // 65^17 mod 3233 is the textbook example.
        assert_eq!(rsa_encrypt(&[65], "17", "3233"), Some(vec![0x0a, 0xe6]));
    }
}
