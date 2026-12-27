//! Draws only what changed since the last frame.
//!
//! A frame is first written down as a list of calls, each a few triangles that belong to one thing.
//! Comparing that with the list of the frame before tells which blocks of the canvas can look
//! different, and only those are filled again, by all the triangles that touch them and in the same
//! order. A call that is sure to be the same as before is copied instead of computed.

use crate::canvas::Canvas;
use crate::palette::Palette;
use crate::raster::{Pen, Raster, TexturePlane, Triangle};
use std::hash::{Hash, Hasher};

/// Blocks are squares of this many pixels.
const BLOCK: i32 = 16;
/// Transparent triangles read the pixel to the right of the one they write, so what happens there
/// matters too. This allows for as many layers of them.
const READS: i32 = 8;
/// How far ahead to look for a call in the list of the frame before.
const AHEAD: usize = 24;
/// Coordinates beyond this overflow somewhere, and can end up anywhere.
const TAME: i32 = 8000;

const FLAT: u8 = 255;
const GOURAUD: u8 = 254;
/// The textures that move.
pub(crate) const FLOWING: [usize; 2] = [17, 24];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Command {
    triangle: Triangle,
    /// The colour, or that of each corner.
    paint: [i32; 3],
    /// Index into the planes of the call.
    plane: u16,
    texture: u8,
    transparency: u8,
    clip: bool,
}

/// Left, top, right and bottom, all inclusive.
type Area = [i32; 4];

const NOWHERE: Area = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];

impl Command {
    fn area(&self) -> Area {
        let Triangle { x: [a, b, c], y: [d, e, f] } = self.triangle;
        let area = [a.min(b).min(c), d.min(e).min(f), a.max(b).max(c), d.max(e).max(f)];
        if area[0].min(area[1]) < -TAME || area[2].max(area[3]) > TAME { [-TAME, -TAME, TAME, TAME] } else { area }
    }
}

#[derive(Clone, Copy)]
struct Call {
    key: u64,
    /// Where its commands and planes start. They end where those of the next call start.
    commands: u32,
    planes: u32,
    area: Area,
    /// Where the mouse would be on it, edges excluded.
    pick: Option<Area>,
    /// Whether it depends on nothing but the key and where the camera is.
    fixed: bool,
    /// Bits for the entries of [`FLOWING`] that it shows.
    flows: u8,
    /// Transparency that it leaves behind, if it sets that at all.
    transparency: Option<u8>,
}

#[derive(Default)]
struct Frame {
    calls: Vec<Call>,
    commands: Vec<Command>,
    planes: Vec<TexturePlane>,
}

impl Frame {
    fn parts(&self, call: usize) -> (&[Command], &[TexturePlane]) {
        let (from, to) = (&self.calls[call], self.calls.get(call + 1));
        let (commands, planes) = to.map_or((self.commands.len(), self.planes.len()), |t| (t.commands as usize, t.planes as usize));
        (&self.commands[from.commands as usize..commands], &self.planes[from.planes as usize..planes])
    }

    fn clear(&mut self) {
        self.calls.clear();
        self.commands.clear();
        self.planes.clear();
    }
}

/// Blocks of the canvas, a word for each row of them.
#[derive(Default)]
struct Blocks(Vec<u64>);

impl Blocks {
    fn columns(left: i32, right: i32) -> u64 {
        let (left, right) = ((left.max(0) / BLOCK).min(64), (right / BLOCK).min(63));
        if right < left { 0 } else { (u64::MAX >> (63 - (right - left))) << left }
    }

    /// Calls `each` for every row of blocks that an area is in, with the columns.
    fn rows(area: &Area, count: usize) -> Option<(std::ops::Range<usize>, u64)> {
        // Edges are rounded, which can take a pixel more.
        let [left, top, right, bottom] = [area[0] - READS - 1, area[1] - 1, area[2] + 1, area[3] + 1];
        if right < 0 || bottom < 0 || area[2] < area[0] {
            return None;
        }
        let (first, last) = ((top.max(0) / BLOCK) as usize, (bottom / BLOCK) as usize);
        (first < count).then(|| (first..(last + 1).min(count), Self::columns(left, right)))
    }

    fn add(&mut self, area: &Area) {
        if let Some((rows, columns)) = Self::rows(area, self.0.len()) {
            self.0[rows].iter_mut().for_each(|r| *r |= columns);
        }
    }

    /// The rows of pixels from the first to the last marked block that an area touches.
    fn touched(&self, area: &Area) -> Option<(i32, i32)> {
        let (rows, columns) = Self::rows(area, self.0.len())?;
        let hit = |r: &usize| self.0[*r] & columns != 0;
        let first = rows.clone().find(hit)?;
        let last = rows.rev().find(hit)?;
        Some((first as i32 * BLOCK, (last as i32 + 1) * BLOCK))
    }

    fn count(&self) -> u32 {
        self.0.iter().map(|r| r.count_ones()).sum()
    }

    /// Runs of marked pixels: row, start and length.
    fn runs(&self, width: i32, height: i32, widen: i32) -> impl Iterator<Item = (usize, usize, usize)> {
        self.0.iter().enumerate().flat_map(move |(row, &marks)| {
            let ys = row as i32 * BLOCK..((row as i32 + 1) * BLOCK).min(height);
            std::iter::successors(next_run(marks, 0), move |&(_, end)| next_run(marks, end)).flat_map(move |(from, to)| {
                let (x, end) = (from as i32 * BLOCK, (to as i32 * BLOCK + widen).min(width));
                ys.clone().filter(move |_| x < end).map(move |y| (y as usize, x as usize, (end - x) as usize))
            })
        })
    }
}

/// The next run of ones at or after a bit, as its first bit and the one after its last.
fn next_run(marks: u64, from: u32) -> Option<(u32, u32)> {
    let left = marks.checked_shr(from)?;
    if left == 0 {
        return None;
    }
    let start = from + left.trailing_zeros();
    Some((start, start + (marks >> start).trailing_ones()))
}

/// Quick, and good enough for keys that never leave the process.
#[derive(Default)]
struct Mixer(u64);

impl Hasher for Mixer {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    fn write_u64(&mut self, word: u64) {
        let mixed = (self.0 ^ word) as u128 * 0x9e37_79b9_7f4a_7c15;
        self.0 = (mixed >> 64) as u64 ^ mixed as u64;
    }

    fn write_i32(&mut self, word: i32) {
        self.write_u64(word as u32 as u64 | 1 << 32);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

pub(crate) fn key(of: &impl Hash) -> u64 {
    let mut mixer = Mixer(1);
    of.hash(&mut mixer);
    mixer.finish()
}

/// What the picture depends on besides the calls. If it is different, nothing carries over.
pub(crate) type Stamp = [u64; 6];

pub(crate) struct Replay {
    now: Frame,
    before: Frame,
    stamp: Stamp,
    /// Whether the frame before was seen the same way.
    steady: bool,
    /// Calls of the frame before up to here are dealt with.
    cursor: usize,
    dirty: Blocks,
    /// Flowing textures that moved, and how far they were.
    moved: u8,
    scrolls: [u8; 2],
    /// The last scene, and room to draw parts of the next.
    scene: Canvas,
    scratch: Canvas,
    /// A call in the making.
    open: Option<Call>,
}

impl Replay {
    pub fn new(width: i32, height: i32) -> Self {
        let canvas = || Canvas::new(width as usize, height as usize);
        Replay {
            now: Frame::default(),
            before: Frame::default(),
            stamp: [0; 6],
            steady: false,
            cursor: 0,
            dirty: Blocks::default(),
            moved: 0,
            scrolls: [0; 2],
            scene: canvas(),
            scratch: canvas(),
            open: None,
        }
    }

    pub fn fits(&self, canvas: &Canvas) -> bool {
        (self.scene.width(), self.scene.height()) == (canvas.width(), canvas.height())
    }

    pub fn scrolls(&self) -> [u8; 2] {
        self.scrolls
    }

    pub fn begin(&mut self, stamp: Stamp, scrolls: [u8; 2]) {
        std::mem::swap(&mut self.now, &mut self.before);
        self.now.clear();
        self.steady = self.stamp == stamp;
        self.stamp = stamp;
        self.cursor = 0;
        self.moved = (0..2).filter(|&i| scrolls[i] != self.scrolls[i]).map(|i| 1 << i).sum();
        self.scrolls = scrolls;
        self.dirty.0.clear();
        self.dirty.0.resize((self.scene.height() as usize).div_ceil(BLOCK as usize), 0);
    }

    fn find(&self, key: u64) -> Option<usize> {
        let ahead = self.before.calls.get(self.cursor..)?;
        ahead.iter().take(AHEAD).position(|c| c.key == key).map(|i| self.cursor + i)
    }

    /// Counts everything before a call of the frame before as gone, and that call as dealt with.
    fn pass(&mut self, call: usize) {
        for gone in &self.before.calls[self.cursor..call] {
            self.dirty.add(&gone.area);
        }
        self.cursor = call + 1;
    }

    /// Copies a call from the frame before, if it is there, sure to be the same, and not under the
    /// mouse. Returns the transparency it leaves behind and which textures it shows.
    pub fn reuse(&mut self, key: u64, mouse: Option<(i32, i32)>) -> Option<(Option<u8>, u8)> {
        if !self.steady {
            return None;
        }
        let found = self.find(key)?;
        let call = self.before.calls[found];
        let on = |[left, top, right, bottom]: Area| mouse.is_some_and(|(x, y)| x > left && x < right && y > top && y < bottom);
        if !call.fixed || call.pick.is_some_and(on) {
            return None;
        }
        self.pass(found);
        if call.flows & self.moved != 0 {
            self.dirty.add(&call.area);
        }
        let (commands, planes) = self.before.parts(found);
        self.now.calls.push(Call { commands: self.now.commands.len() as u32, planes: self.now.planes.len() as u32, ..call });
        self.now.commands.extend_from_slice(commands);
        self.now.planes.extend_from_slice(planes);
        Some((call.transparency, call.flows))
    }

    pub fn open(&mut self, key: u64) {
        let (commands, planes) = (self.now.commands.len() as u32, self.now.planes.len() as u32);
        self.open = Some(Call { key, commands, planes, area: NOWHERE, pick: None, fixed: true, flows: 0, transparency: None });
    }

    pub fn close(&mut self, pick: Option<Area>, fixed: bool, transparency: u8, sets: bool) {
        let Some(mut call) = self.open.take() else { return };
        for command in &self.now.commands[call.commands as usize..] {
            let [left, top, right, bottom] = command.area();
            let a = &mut call.area;
            *a = [a[0].min(left), a[1].min(top), a[2].max(right), a[3].max(bottom)];
            for (i, &texture) in FLOWING.iter().enumerate() {
                call.flows |= ((command.texture as usize == texture) as u8) << i;
            }
        }
        let sets = sets || self.now.commands.len() > call.commands as usize;
        (call.pick, call.fixed, call.transparency) = (pick, fixed, sets.then_some(transparency));
        self.now.calls.push(call);
        if !self.steady {
            return;
        }
        let Some(found) = self.find(call.key) else {
            self.dirty.add(&call.area);
            return;
        };
        self.pass(found);
        if call.flows & self.moved != 0 || self.before.parts(found) != self.now.parts(self.now.calls.len() - 1) {
            self.dirty.add(&self.before.calls[found].area);
            self.dirty.add(&call.area);
        }
    }

    fn push(&mut self, triangle: &Triangle, paint: [i32; 3], plane: u16, texture: u8, transparency: u8, clip: bool) {
        self.now.commands.push(Command { triangle: *triangle, paint, plane, texture, transparency, clip });
    }

    pub fn flat(&mut self, t: &Triangle, rgb: u32, transparency: u8, clip: bool) {
        self.push(t, [rgb as i32, 0, 0], 0, FLAT, transparency, clip);
    }

    pub fn gouraud(&mut self, t: &Triangle, hsl: [i32; 3], transparency: u8, clip: bool) {
        self.push(t, hsl, 0, GOURAUD, transparency, clip);
    }

    pub fn textured(&mut self, t: &Triangle, shade: [i32; 3], plane: &TexturePlane, texture: usize, clip: bool) {
        let first = self.open.as_ref().map_or(0, |c| c.planes as usize);
        // The faces of a loc often share one.
        if self.now.planes.len() == first || self.now.planes.last() != Some(plane) {
            self.now.planes.push(*plane);
        }
        self.push(t, shade, (self.now.planes.len() - 1 - first) as u16, texture as u8, 0, clip);
    }

    /// Fills what changed, and puts the scene on the canvas. Returns whether anything did.
    pub fn finish(&mut self, canvas: &mut Canvas, palette: &Palette, pen: &mut Pen) -> bool {
        for gone in self.before.calls.get(self.cursor..).unwrap_or_default() {
            self.dirty.add(&gone.area);
        }
        let (width, height) = (canvas.width(), canvas.height());
        let blocks = self.dirty.0.len() as u32 * (width as u32).div_ceil(BLOCK as u32);
        let marked = self.dirty.count();
        // Copying parts is not worth it for most of the canvas.
        if !self.steady || marked * 4 > blocks * 3 {
            self.scene.clear();
            Self::fill(&self.now, None, &mut self.scene, palette, pen);
        } else if marked > 0 {
            for (y, x, len) in self.dirty.runs(width, height, READS) {
                let at = y * width as usize + x;
                self.scratch.pixels[at..at + len].fill(0);
            }
            Self::fill(&self.now, Some(&self.dirty), &mut self.scratch, palette, pen);
            for (y, x, len) in self.dirty.runs(width, height, 0) {
                let at = y * width as usize + x;
                self.scene.pixels[at..at + len].copy_from_slice(&self.scratch.pixels[at..at + len]);
            }
        }
        canvas.pixels.copy_from_slice(&self.scene.pixels);
        !self.steady || marked > 0
    }

    fn fill(frame: &Frame, dirty: Option<&Blocks>, canvas: &mut Canvas, palette: &Palette, pen: &mut Pen) {
        let transparency = pen.transparency;
        let mut raster = Raster { canvas, palette, pen };
        for (i, call) in frame.calls.iter().enumerate() {
            if dirty.is_some_and(|d| d.touched(&call.area).is_none()) {
                continue;
            }
            let (commands, planes) = frame.parts(i);
            for c in commands {
                if let Some(dirty) = dirty {
                    let Some(rows) = dirty.touched(&c.area()) else { continue };
                    raster.pen.rows = rows;
                }
                raster.pen.transparency = c.transparency;
                match c.texture {
                    FLAT => raster.flat_clip(&c.triangle, c.paint[0] as u32, c.clip),
                    GOURAUD => raster.gouraud_clip(&c.triangle, c.paint, c.clip),
                    texture => raster.textured_clip(&c.triangle, c.paint, &planes[c.plane as usize], texture as usize, c.clip),
                }
            }
        }
        raster.pen.transparency = transparency;
        raster.pen.rows = Pen::ALL_ROWS;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_cover_areas() {
        let mut blocks = Blocks(vec![0; 4]);
        blocks.add(&[40, 20, 47, 30]);
        // Reaches left for what reads it, and a pixel each way for rounding.
        assert_eq!(blocks.0, [0, 0b1110 & !0b1000 | 0b1000, 0, 0]);
        assert_eq!(blocks.touched(&[60, 0, 70, 63]), Some((16, 32)));
        assert_eq!(blocks.touched(&[80, 0, 90, 63]), None);
        blocks.add(&NOWHERE);
        blocks.add(&[-50, -50, -20, -20]);
        blocks.add(&[600, 600, 700, 700]);
        assert_eq!(blocks.count(), 3);
        assert_eq!(blocks.runs(60, 18, 0).collect::<Vec<_>>(), [(16, 16, 44), (17, 16, 44)]);
    }

    #[test]
    fn empty_calls_leave_transparency_alone() {
        let mut replay = Replay::new(32, 32);
        replay.begin([1; 6], [0; 2]);
        replay.open(1);
        replay.flat(&Triangle { x: [0, 9, 0], y: [0, 0, 9] }, 0xffffff, 70, false);
        replay.close(None, true, 70, false);
        // Nothing drawn, so what it ends with is only what was left before it.
        replay.open(2);
        replay.close(None, true, 70, false);
        replay.open(3);
        replay.close(None, true, 0, true);
        replay.begin([1; 6], [0; 2]);
        let left = |r: &mut Replay, key| r.reuse(key, None).map(|(transparency, _)| transparency);
        assert_eq!([1, 2, 3].map(|key| left(&mut replay, key)), [Some(Some(70)), Some(None), Some(Some(0))]);
    }

    #[test]
    fn runs_of_ones() {
        let runs = |marks| std::iter::successors(next_run(marks, 0), |&(_, end)| next_run(marks, end)).collect::<Vec<_>>();
        assert_eq!(runs(0), []);
        assert_eq!(runs(u64::MAX), [(0, 64)]);
        assert_eq!(runs(0b1011 | 1 << 63), [(0, 2), (3, 4), (63, 64)]);
    }
}
