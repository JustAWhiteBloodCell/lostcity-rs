//! Drawing models: projection, hidden faces, back-to-front order, and finding what the mouse is on.

use crate::model::{Bounds, FLAT, HIDDEN, Model, TEXTURED};
use crate::raster::{Raster, TexturePlane, Triangle};
use crate::tables::{DEPTH_RECIPROCAL, Turn};

/// Nothing closer than this is drawn.
const NEAR: i32 = 50;
const FAR: i32 = 3500;
/// Marks a vertex that is too close to project.
const TOO_NEAR: i32 = -5000;
/// More distinct depths than this, or more faces at one depth, are not drawn.
const DEPTHS: i32 = 1500;
const FACES_PER_DEPTH: u16 = 512;
/// Faces with these two priorities are mixed in with the others by depth.
const MIXED: usize = 10;

/// A model as it is drawn: usually [`Model`] itself, or one with its vertices moved by animation.
#[derive(Clone, Copy)]
pub(crate) struct Posed<'a> {
    pub model: &'a Model,
    pub x: &'a [i32],
    pub y: &'a [i32],
    pub z: &'a [i32],
    pub alpha: Option<&'a [u8]>,
    pub bounds: Bounds,
    /// Whether the mouse only needs to be within the model's bounds to be on it.
    pub pick_by_bounds: bool,
}

impl<'a> From<&'a Model> for Posed<'a> {
    fn from(m: &'a Model) -> Self {
        Posed {
            model: m,
            x: &m.x,
            y: &m.y,
            z: &m.z,
            alpha: m.alpha.as_ref().map(|a| &a[..]),
            bounds: m.bounds,
            pick_by_bounds: false,
        }
    }
}

/// How the camera looks.
#[derive(Clone, Copy)]
pub(crate) struct Eye {
    pub pitch: Turn,
    pub yaw: Turn,
}

/// The mouse, and what it is on.
#[derive(Debug, Default)]
pub(crate) struct Picker {
    pub mouse: Option<(i32, i32)>,
    pub picked: Vec<i32>,
}

impl Picker {
    fn push(&mut self, typecode: i32) {
        if self.picked.len() < 1000 {
            self.picked.push(typecode);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Face {
    index: u16,
    depth: u16,
    near: bool,
    clip: bool,
}

/// Working memory for drawing models. Contents carry over between models only where the original
/// relies on it.
#[derive(Default)]
pub(crate) struct ModelScratch {
    screen: Vec<[i32; 3]>,
    /// Positions relative to the camera, written only when needed.
    view: Vec<[i32; 3]>,
    visible: Vec<Face>,
    /// Per depth, the number of faces and later where they start.
    starts: Vec<u16>,
    sorted: Vec<Face>,
    layers: [Vec<Face>; 12],
}

impl ModelScratch {
    /// Draws a model on its own, as in an interface or an item icon.
    pub fn draw_object(&mut self, raster: &mut Raster, posed: &Posed, [pitch, yaw, roll]: [i32; 3], eye_pitch: i32, eye: [i32; 3]) {
        let turns = [pitch, yaw, roll].map(Turn::new);
        let eye_turn = Turn::new(eye_pitch);
        let mid_z = eye_turn.apply(eye[2], eye[1]).0;
        let (cx, cy) = (raster.pen.origin_x, raster.pen.origin_y);
        self.reserve(posed);
        let needs_view = !posed.model.axes.is_empty();
        for (v, ((&x, &y), &z)) in posed.x.iter().zip(posed.y).zip(posed.z).enumerate() {
            let (mut x, mut y, mut z) = (x, y, z);
            if roll != 0 {
                (x, y) = turns[2].apply(x, y);
            }
            if pitch != 0 {
                (z, y) = turns[0].apply(z, y);
            }
            if yaw != 0 {
                (x, z) = turns[1].apply(x, z);
            }
            x += eye[0];
            (z, y) = eye_turn.apply(z + eye[2], y + eye[1]);
            let project = |v: i32| if z == 0 { 0 } else { (v << 9).wrapping_div(z) };
            self.screen[v] = [cx.wrapping_add(project(x)), cy.wrapping_add(project(y)), z.wrapping_sub(mid_z)];
            if needs_view {
                self.view[v] = [x, y, z];
            }
        }
        self.draw_faces(raster, posed, false, None);
    }

    /// Draws a model in the world. `at` is relative to the camera. If the mouse is on it and
    /// `typecode` is positive, that is added to what was picked. `key` stands for all of that except
    /// the mouse.
    pub fn draw_in_world(&mut self, raster: &mut Raster, picker: &mut Picker, posed: &Posed, yaw: i32, eye: &Eye, at: [i32; 3], typecode: i32, key: u64) {
        raster.pen.open(key);
        let mut pick = None;
        let clipped = self.draw_in_view(raster, picker, posed, yaw, eye, at, typecode, &mut pick);
        // Where the near plane cuts a face, its transparency depends on what was drawn before.
        raster.pen.close(pick, !clipped, false);
    }

    /// Returns whether it reaches in front of the near plane.
    fn draw_in_view(&mut self, raster: &mut Raster, picker: &mut Picker, posed: &Posed, yaw: i32, eye: &Eye, at: [i32; 3], typecode: i32, area: &mut Option<[i32; 4]>) -> bool {
        let bounds = posed.bounds;
        let clip = raster.canvas.clip();
        let (half_width, half_height) = (clip.x1 / 2, clip.y1 / 2);
        let (mid_x, level_z) = eye.yaw.apply(at[0], at[2]);
        let (mid_z, mid_y) = eye.pitch.apply(level_z, at[1]);
        let scale = |by: i32, turn: i32| by.wrapping_mul(turn) >> 16;

        let (radius_cos, radius_sin) = (scale(bounds.radius, eye.pitch.cos), scale(bounds.radius, eye.pitch.sin));
        let max_z = mid_z + radius_cos;
        if max_z <= NEAR || mid_z >= FAR {
            return false;
        }
        let (left, right) = ((mid_x - bounds.radius) << 9, (mid_x + bounds.radius) << 9);
        if left / max_z >= half_width || right / max_z <= -half_width {
            return false;
        }
        let bottom = (mid_y + radius_sin) << 9;
        let top = (mid_y - (radius_sin + scale(bounds.above, eye.pitch.cos))) << 9;
        if bottom / max_z <= -half_height || top / max_z >= half_height {
            return false;
        }
        let mut clipped = mid_z - (radius_cos + scale(bounds.above, eye.pitch.sin)) <= NEAR;

        let mut pick = None;
        if typecode > 0 {
            let min_z = (mid_z - radius_cos).max(NEAR);
            let spread = |mid: i32, low: i32, high: i32| if mid > 0 { (low / max_z, high / min_z) } else { (low / min_z, high / max_z) };
            let ((left, right), (top, bottom)) = (spread(mid_x, left, right), spread(mid_y, top, bottom));
            let (ox, oy) = (raster.pen.origin_x, raster.pen.origin_y);
            let (left, top, right, bottom) = (left + ox, top + oy, right + ox, bottom + oy);
            *area = Some([left, top, right, bottom]);
            if let Some(mouse) = picker.mouse.filter(|&(x, y)| x > left && x < right && y > top && y < bottom) {
                if posed.pick_by_bounds {
                    picker.push(typecode);
                } else {
                    pick = Some((picker, mouse, typecode));
                }
            }
        }

        self.reserve(posed);
        let turn = (yaw != 0).then(|| Turn::new(yaw));
        let (cx, cy) = (raster.pen.origin_x, raster.pen.origin_y);
        let needs_view = !posed.model.axes.is_empty();
        let slots = self.screen.iter_mut().zip(&mut self.view);
        for (((&x, &y), &z), (screen, view)) in posed.x.iter().zip(posed.y).zip(posed.z).zip(slots) {
            let (x, z) = turn.map_or((x, z), |t| t.apply(x, z));
            let (x, z) = eye.yaw.apply(x + at[0], z + at[2]);
            let (z, y) = eye.pitch.apply(z, y + at[1]);
            screen[2] = z - mid_z;
            if z >= NEAR {
                screen[0] = cx + (x << 9) / z;
                screen[1] = cy + (y << 9) / z;
            } else {
                screen[0] = TOO_NEAR;
                clipped = true;
            }
            if clipped || needs_view {
                *view = [x, y, z];
            }
        }
        self.draw_faces(raster, posed, clipped, pick);
        clipped
    }

    fn reserve(&mut self, posed: &Posed) {
        if self.screen.len() < posed.x.len() {
            self.screen.resize(posed.x.len(), [0; 3]);
            self.view.resize(posed.x.len(), [0; 3]);
        }
    }

    fn draw_faces(&mut self, raster: &mut Raster, posed: &Posed, clipped: bool, mut pick: Option<(&mut Picker, (i32, i32), i32)>) {
        let (model, bounds) = (posed.model, posed.bounds);
        let depths = bounds.max_depth.clamp(0, DEPTHS) as usize;
        self.starts.clear();
        self.starts.resize(depths + 1, 0);
        self.visible.clear();
        let right = raster.canvas.clip().x1 - 1;
        let types = model.types.as_ref().map(|t| &t[..]);
        for (f, corners) in model.faces.iter().enumerate() {
            if types.is_some_and(|t| t[f] == HIDDEN) {
                continue;
            }
            let [a, b, c] = corners.map(|v| self.screen[v as usize]);
            let near = clipped && (a[0] == TOO_NEAR || b[0] == TOO_NEAR || c[0] == TOO_NEAR);
            let mut clip = false;
            if !near {
                let t = Triangle { x: [a[0], b[0], c[0]], y: [a[1], b[1], c[1]] };
                if pick.as_ref().is_some_and(|(_, m, _)| t.box_contains(m.0, m.1))
                    && let Some((picker, _, typecode)) = pick.take()
                {
                    picker.push(typecode);
                }
                if !t.faces_viewer() {
                    continue;
                }
                clip = t.leaves(right);
            }
            let depth = (a[2].wrapping_add(b[2]).wrapping_add(c[2])) / 3 + bounds.min_depth;
            if !(0..DEPTHS).contains(&depth) {
                // The original runs off its tables here and gives up on the model.
                return;
            }
            // Deeper faces than the bounds allow for are left out.
            if let Some(count) = self.starts[..depths].get_mut(depth as usize) {
                *count += 1;
                if *count <= FACES_PER_DEPTH {
                    self.visible.push(Face { index: f as u16, depth: depth as u16, near, clip });
                } else if model.priorities.is_some() {
                    return;
                }
            }
        }

        // Counting sort, deepest first and otherwise in model order.
        let mut start = 0;
        for count in self.starts[..depths].iter_mut().rev() {
            start += (*count).min(FACES_PER_DEPTH);
            *count = start - (*count).min(FACES_PER_DEPTH);
        }
        self.sorted.clear();
        self.sorted.resize(self.visible.len(), Face::default());
        for &face in &self.visible {
            let at = &mut self.starts[face.depth as usize];
            self.sorted[*at as usize] = face;
            *at += 1;
        }

        let mut draw = |face: Face| draw_face(raster, posed, &self.screen, &self.view, face);
        let Some(priorities) = &model.priorities else {
            self.sorted.iter().copied().for_each(draw);
            return;
        };
        self.layers.iter_mut().for_each(Vec::clear);
        for &face in &self.sorted {
            match self.layers.get_mut(priorities[face.index as usize] as usize) {
                Some(layer) => layer.push(face),
                None => return,
            }
        }
        let average = |a: usize, b: usize| {
            let (a, b) = (&self.layers[a], &self.layers[b]);
            let sum: u32 = a.iter().chain(b).map(|f| f.depth as u32).sum();
            sum.checked_div((a.len() + b.len()) as u32).unwrap_or(0)
        };
        let mut mixed = self.layers[MIXED].iter().chain(&self.layers[MIXED + 1]).peekable();
        for (layer, faces) in self.layers[..MIXED].iter().enumerate() {
            let beyond = match layer {
                0 => average(1, 2),
                3 => average(3, 4),
                5 => average(6, 8),
                _ => u32::MAX,
            };
            while let Some(face) = mixed.next_if(|f| f.depth as u32 > beyond) {
                draw(*face);
            }
            faces.iter().copied().for_each(&mut draw);
        }
        mixed.copied().for_each(draw);
    }
}

fn draw_face(raster: &mut Raster, posed: &Posed, screen: &[[i32; 3]], view: &[[i32; 3]], face: Face) {
    let model = posed.model;
    let f = face.index as usize;
    let corners = model.faces[f].map(usize::from);
    let kind = model.types.as_ref().map_or(0, |t| t[f]);
    let Some(shade) = model.shade.get(f).map(|s| s.map(i32::from)) else { return };
    let paint = Paint { model, view, f, kind, flat: shade[0] };

    if !face.near {
        // Faces cut off by the near plane keep the transparency of whatever came before.
        raster.pen.transparency = posed.alpha.map_or(0, |a| a[f]);
        let [a, b, c] = corners.map(|v| screen[v]);
        let t = Triangle { x: [a[0], b[0], c[0]], y: [a[1], b[1], c[1]] };
        paint.fill(raster, &t, shade, face.clip);
        return;
    }

    // Cut off the corners in front of the near plane, which leaves up to four.
    let (cx, cy) = (raster.pen.origin_x, raster.pen.origin_y);
    let mut cut = [[0i32; 3]; 6];
    let mut n = 0;
    for i in 0..3 {
        let here = view[corners[i]];
        if here[2] >= NEAR {
            let s = screen[corners[i]];
            cut[n] = [s[0], s[1], shade[i]];
            n += 1;
            continue;
        }
        for j in [(i + 2) % 3, (i + 1) % 3] {
            let there = view[corners[j]];
            if there[2] >= NEAR {
                let part = DEPTH_RECIPROCAL.get(there[2].wrapping_sub(here[2]) as usize).copied().unwrap_or(0);
                let part = (NEAR - here[2]).wrapping_mul(part);
                let mix = |from: i32, to: i32| from.wrapping_add(to.wrapping_sub(from).wrapping_mul(part) >> 16);
                cut[n] = [cx + (mix(here[0], there[0]) << 9) / NEAR, cy + (mix(here[1], there[1]) << 9) / NEAR, mix(shade[i], shade[j])];
                n += 1;
            }
        }
    }
    let triangle = |i: [usize; 3]| Triangle { x: i.map(|i| cut[i][0]), y: i.map(|i| cut[i][1]) };
    let first = triangle([0, 1, 2]);
    if n < 3 || !first.faces_viewer() {
        return;
    }
    let second = (n == 4).then(|| triangle([0, 2, 3]));
    let clip = raster.needs_clip(&first) || second.is_some_and(|t| raster.needs_clip(&t));
    paint.fill(raster, &first, [0, 1, 2].map(|i| cut[i][2]), clip);
    if let Some(second) = second {
        paint.fill(raster, &second, [0, 2, 3].map(|i| cut[i][2]), clip);
    }
}

/// What a face is covered with.
struct Paint<'a> {
    model: &'a Model,
    view: &'a [[i32; 3]],
    f: usize,
    kind: i16,
    flat: i32,
}

impl Paint<'_> {
    fn fill(&self, raster: &mut Raster, t: &Triangle, shade: [i32; 3], clip: bool) {
        let shade = if self.kind & FLAT != 0 { [self.flat; 3] } else { shade };
        if self.kind & TEXTURED == 0 {
            if self.kind & FLAT != 0 {
                raster.flat_clip(t, raster.palette.rgb(self.flat), clip);
            } else {
                raster.gouraud_clip(t, shade, clip);
            }
            return;
        }
        let axes = self.model.axes.get((self.kind >> 2) as usize);
        let [origin, u, v] = axes.map_or([[0; 3]; 3], |a| a.map(|v| self.view[v as usize]));
        let texture = self.model.colours.as_ref().map_or(0, |c| c[self.f]);
        raster.textured_clip(t, shade, &TexturePlane { origin, u, v }, texture as usize, clip);
    }
}
