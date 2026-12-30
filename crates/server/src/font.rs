//! How wide text is, so that dialogue can be broken into lines.

use crate::types::Error;
use lc_io::{JagFile, Reader};

pub struct Font {
    advance: [i32; 256],
}

fn colour_at(text: &[char], at: usize) -> bool {
    text[at] == '@' && text.get(at + 4) == Some(&'@')
}

impl Font {
    pub fn load(title: &JagFile, name: &str, quill: bool) -> Result<Self, Error> {
        let data = title.read(&format!("{name}.dat"))?;
        let index = title.read("index.dat")?;
        let (mut data, mut index) = (Reader::new(&data), Reader::new(&index));
        index.pos = data.g2() as usize + 4;
        let colours = index.g1() as usize;
        index.skip(colours.saturating_sub(1) * 3);
        let mut advance = [0; 256];
        for advance in &mut advance {
            index.skip(2);
            let (w, h) = (index.g2() as usize, index.g2() as usize);
            let by_column = index.g1() == 1;
            let pixels = data.gdata(w * h);
            let ink = |x: usize| -> usize {
                (h / 7..h).filter_map(|y| pixels.get(if by_column { x * h + y } else { x + y * w })).map(|&p| p as usize).sum()
            };
            *advance = w as i32 + 2;
            if w > 0 {
                // Letters that hardly touch a side may stand closer.
                *advance -= (ink(0) <= h / 7) as i32 + (ink(w - 1) <= h / 7) as i32;
            }
        }
        advance[32] = advance[if quill { 73 } else { 105 }];
        Ok(Font { advance })
    }

    pub fn width(&self, text: &[char]) -> i32 {
        let (mut width, mut at) = (0, 0);
        while at < text.len() {
            if colour_at(text, at) {
                at += 5;
            } else {
                width += self.advance[text[at] as usize & 0xff];
                at += 1;
            }
        }
        width
    }

    /// Breaks text into lines at spaces and `|`, carrying colours over to the next line.
    pub fn split(&self, text: &str, max: i32) -> Vec<String> {
        let mut text: Vec<char> = text.chars().collect();
        if text.is_empty() {
            return vec![String::new()];
        }
        let mut lines = Vec::new();
        let mut colour: Option<Vec<char>> = None;
        while !text.is_empty() {
            if self.width(&text) <= max && !text.contains(&'|') {
                lines.push(text.iter().collect());
                break;
            }
            let mut end = text.len();
            for i in 0..text.len() {
                if text[i] == ' ' {
                    if self.width(&text[..i]) > max {
                        break;
                    }
                    end = i;
                } else if text[i] == '|' {
                    end = i;
                    break;
                }
            }
            let line = &text[..end];
            let mut i = 0;
            while i + 4 < line.len() {
                if colour_at(line, i) {
                    if line[i + 1..i + 4] == ['s', 't', 'r'] {
                        colour = None;
                        if line[i + 5..].starts_with(&['@', 'b', 'l', 'a', '@']) {
                            i += 5;
                        }
                    } else {
                        colour = Some(line[i..i + 5].to_vec());
                    }
                    i += 4;
                }
                i += 1;
            }
            lines.push(line.iter().collect());
            text.drain(..(end + 1).min(text.len()));
            if text.first().is_some_and(|&c| c != '|')
                && let Some(saved) = &colour
            {
                const STRUCK: [char; 5] = ['@', 's', 't', 'r', '@'];
                const BLACK: [char; 5] = ['@', 'b', 'l', 'a', '@'];
                if let Some(at) = text.windows(5).position(|w| w == STRUCK) {
                    if !text[at + 5..].starts_with(&BLACK) {
                        text.splice(at + 5..at + 5, BLACK);
                    }
                    colour = None;
                } else {
                    text.splice(0..0, saved.iter().copied());
                }
            }
        }
        lines
    }
}
