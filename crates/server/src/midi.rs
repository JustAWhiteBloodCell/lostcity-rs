//! How long songs play.

use lc_io::Reader;

/// The length of a song in ticks, rounded up and one more.
pub fn ticks(song: Option<Vec<u8>>) -> i32 {
    let ms = song.as_deref().and_then(millis).unwrap_or(0.0);
    (ms / 600.0).ceil() as i32 + 1
}

/// Some songs are wrapped in a RIFF file.
fn unwrap(data: &[u8]) -> Option<&[u8]> {
    if !data.starts_with(b"RIFF") {
        return Some(data);
    }
    let mut at = 12;
    while let Some(head) = data.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if head.starts_with(b"data") {
            return data.get(at + 8..at + 8 + size);
        }
        at += 8 + size + size % 2;
    }
    None
}

fn var_len(r: &mut Reader) -> usize {
    let mut value = 0;
    for _ in 0..4 {
        let b = r.g1() as usize;
        value = value << 7 | b & 0x7f;
        if b & 0x80 == 0 {
            break;
        }
    }
    value
}

fn millis(data: &[u8]) -> Option<f64> {
    let mut r = Reader::new(unwrap(data)?);
    if r.gdata(4) != b"MThd" {
        return None;
    }
    let head = r.g4() as usize;
    r.g2();
    let (tracks, division) = (r.g2(), r.g2());
    r.skip(head.checked_sub(6)?);
    let mut end = 0;
    let mut tempos: Vec<(usize, usize)> = Vec::new();
    for _ in 0..tracks {
        if r.gdata(4) != b"MTrk" {
            return None;
        }
        let len = r.g4() as usize;
        let mut t = Reader::new(r.gdata(len));
        let (mut tick, mut running) = (0, 0);
        while t.remaining() > 0 {
            tick += var_len(&mut t);
            if t.remaining() == 0 {
                break;
            }
            let mut status = t.g1();
            if status < 0x80 {
                t.pos -= 1;
                status = running;
            } else if status < 0xf0 {
                running = status;
            }
            match status {
                0xff => {
                    let kind = t.g1();
                    let len = var_len(&mut t);
                    if kind == 0x51 && len == 3 {
                        tempos.push((tick, t.g3() as usize));
                    } else {
                        t.skip(len);
                    }
                    if kind == 0x2f {
                        break;
                    }
                }
                0xf0 | 0xf7 => {
                    let len = var_len(&mut t);
                    t.skip(len);
                }
                0xf1 | 0xf3 => t.skip(1),
                0xf2 => t.skip(2),
                0xf4.. => {}
                0xc0..=0xdf => t.skip(1),
                0x80.. => t.skip(2),
                _ => return None,
            }
        }
        if t.overrun() {
            return None;
        }
        end = end.max(tick);
    }
    if division & 0x8000 != 0 {
        let per_second = (0x100 - (division >> 8 & 0xff)) * (division & 0xff);
        return Some(if per_second > 0 { (end as f64 / per_second as f64 * 1000.0).round() } else { 0.0 });
    }
    tempos.sort_by_key(|t| t.0);
    let (mut tempo, mut last, mut micros) = (500_000, 0, 0.0);
    for (tick, next) in tempos.into_iter().chain([(end, 0)]) {
        micros += tick.saturating_sub(last) as f64 * tempo as f64 / division.max(1) as f64;
        (tempo, last) = (next, tick.max(last));
    }
    Some((micros / 1000.0).round())
}
