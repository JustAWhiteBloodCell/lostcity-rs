const TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut r = i as u32;
        let mut bit = 0;
        while bit < 8 {
            r = if r & 1 == 1 { (r >> 1) ^ 0xedb8_8320 } else { r >> 1 };
            bit += 1;
        }
        table[i] = r;
        i += 1;
    }
    table
};

/// Standard CRC-32, as the cache index and the login block use it.
pub fn crc32(data: &[u8]) -> i32 {
    !data.iter().fold(u32::MAX, |crc, &b| (crc >> 8) ^ TABLE[((crc ^ b as u32) & 0xff) as usize]) as i32
}

#[cfg(test)]
mod tests {
    #[test]
    fn check_value() {
        assert_eq!(super::crc32(b"123456789") as u32, 0xcbf4_3926);
    }
}
