//! Animation frames and how they move a model.

use crate::model::{Groups, Model};
use crate::tables::Turn;
use lc_io::Reader;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    /// Sets the pivot for the actions that follow.
    Pivot,
    Move,
    Turn,
    Scale,
    Fade,
    Unknown,
}

/// What each transform of a frame acts on.
#[derive(Debug)]
struct Skeleton(Box<[(Action, Box<[u8]>)]>);

#[derive(Debug, Clone, Copy)]
struct Step {
    /// Index into the skeleton.
    part: u8,
    by: [i16; 3],
}

/// One pose.
#[derive(Debug)]
pub struct AnimFrame {
    /// Game ticks to hold it, unless the sequence says otherwise.
    pub delay: u8,
    skeleton: Arc<Skeleton>,
    steps: Box<[Step]>,
}

impl AnimFrame {
    /// Decodes an animation file: frames, with their ids, that share one skeleton.
    /// Returns nothing if the file is damaged.
    pub fn decode(data: &[u8]) -> Vec<(u16, AnimFrame)> {
        Self::try_decode(data).unwrap_or_default()
    }

    fn try_decode(data: &[u8]) -> Option<Vec<(u16, AnimFrame)>> {
        let mut r = Reader::new(data);
        r.pos = data.len().checked_sub(8)?;
        let lengths = [2 + r.g2() as usize, r.g2() as usize, r.g2() as usize, r.g2() as usize, 0];
        let mut pos = 0;
        let [mut head, mut flags, mut values, mut delays, mut base] = lengths.map(|len| {
            let mut r = Reader::new(data);
            r.pos = pos;
            pos += len;
            r
        });

        let count = base.g1() as usize;
        let actions: Vec<Action> = (0..count)
            .map(|_| match base.g1() {
                0 => Action::Pivot,
                1 => Action::Move,
                2 => Action::Turn,
                3 => Action::Scale,
                5 => Action::Fade,
                _ => Action::Unknown,
            })
            .collect();
        let skeleton = actions.iter().map(|&action| (action, (0..base.g1()).map(|_| base.g1() as u8).collect()));
        let skeleton = Arc::new(Skeleton(skeleton.collect()));

        let mut frames = Vec::new();
        for _ in 0..head.g2() {
            let id = head.g2() as u16;
            let mut steps = Vec::new();
            let mut unpivoted = 0;
            for part in 0..head.g1() as usize {
                let set = flags.g1();
                if set == 0 {
                    continue;
                }
                let action = *actions.get(part)?;
                // The file leaves out pivots that merely sit at the centre of their labels.
                if action != Action::Pivot
                    && let Some(pivot) = (unpivoted..part).rev().find(|&p| actions[p] == Action::Pivot)
                {
                    steps.push(Step { part: pivot as u8, by: [0; 3] });
                }
                let still = if action == Action::Scale { 128 } else { 0 };
                let by = std::array::from_fn(|i| if set >> i & 1 != 0 { values.gsmart() as i16 } else { still });
                steps.push(Step { part: part as u8, by });
                unpivoted = part + 1;
            }
            frames.push((id, AnimFrame { delay: delays.g1() as u8, skeleton: skeleton.clone(), steps: steps.into() }));
        }
        let overrun = [head, flags, values, delays, base].iter().any(Reader::overrun);
        (!overrun).then_some(frames)
    }
}

/// The parts of a model that animation changes.
pub(crate) struct Rig<'a> {
    pub x: &'a mut [i32],
    pub y: &'a mut [i32],
    pub z: &'a mut [i32],
    pub alpha: Option<&'a mut [u8]>,
    pub vertices: Option<&'a Groups>,
    pub faces: Option<&'a Groups>,
}

impl Rig<'_> {
    /// Applies `primary`. With a `secondary` frame, `mask` lists in ascending order the parts that
    /// follow that one instead, such as legs that keep walking.
    pub fn animate(&mut self, primary: Option<&AnimFrame>, secondary: Option<&AnimFrame>, mask: &[i32]) {
        let Some(primary) = primary else { return };
        let Some(secondary) = secondary.filter(|_| !mask.is_empty()) else {
            self.apply(primary, &primary.skeleton, |_| true);
            return;
        };
        for (frame, masked) in [(primary, false), (secondary, true)] {
            let mut rest = mask.iter().peekable();
            self.apply(frame, &primary.skeleton, |part| {
                while rest.next_if(|&&m| m < part as i32).is_some() {}
                rest.peek().is_some_and(|&&m| m == part as i32) == masked
            });
        }
    }

    fn apply(&mut self, frame: &AnimFrame, skeleton: &Skeleton, mut wanted: impl FnMut(u8) -> bool) {
        let Some(vertices) = self.vertices else { return };
        let mut pivot = [0i32; 3];
        for step in &frame.steps {
            let Some((action, labels)) = skeleton.0.get(step.part as usize) else { continue };
            // Pivots apply always, but must still be offered to `wanted` to keep it in step.
            if !wanted(step.part) && *action != Action::Pivot {
                continue;
            }
            let by = step.by.map(i32::from);
            let members = labels.iter().flat_map(|&l| vertices.get(l)).map(|&v| v as usize);
            match action {
                Action::Pivot => {
                    let (mut sum, mut count) = ([0i64; 3], 0);
                    for v in members {
                        for (s, c) in sum.iter_mut().zip([self.x[v], self.y[v], self.z[v]]) {
                            *s += c as i64;
                        }
                        count += 1;
                    }
                    pivot = std::array::from_fn(|i| sum[i].checked_div(count).unwrap_or(0) as i32 + by[i]);
                }
                Action::Move => {
                    for v in members {
                        self.x[v] = self.x[v].wrapping_add(by[0]);
                        self.y[v] = self.y[v].wrapping_add(by[1]);
                        self.z[v] = self.z[v].wrapping_add(by[2]);
                    }
                }
                Action::Turn => {
                    let [pitch, yaw, roll] = by.map(|a| (a & 0xff) * 8);
                    let turns = [pitch, yaw, roll].map(Turn::new);
                    self.around(members, pivot, |[mut x, mut y, mut z]| {
                        if roll != 0 {
                            (x, y) = turns[2].apply(x, y);
                        }
                        if pitch != 0 {
                            (z, y) = turns[0].apply(z, y);
                        }
                        if yaw != 0 {
                            (x, z) = turns[1].apply(x, z);
                        }
                        [x, y, z]
                    });
                }
                Action::Scale => {
                    self.around(members, pivot, |p| std::array::from_fn(|i| (p[i] as i64 * by[i] as i64 / 128) as i32));
                }
                Action::Fade => {
                    if let (Some(groups), Some(alpha)) = (self.faces, &mut self.alpha) {
                        for &f in labels.iter().flat_map(|&l| groups.get(l)) {
                            let a = &mut alpha[f as usize];
                            *a = (*a as i32 + by[0] * 8).clamp(0, 255) as u8;
                        }
                    }
                }
                Action::Unknown => {}
            }
        }
    }

    fn around(&mut self, members: impl Iterator<Item = usize>, pivot: [i32; 3], change: impl Fn([i32; 3]) -> [i32; 3]) {
        for v in members {
            let at = [self.x[v], self.y[v], self.z[v]];
            let to = change(std::array::from_fn(|i| at[i].wrapping_sub(pivot[i])));
            [self.x[v], self.y[v], self.z[v]] = std::array::from_fn(|i| to[i].wrapping_add(pivot[i]));
        }
    }
}

impl Model {
    /// Applies animation frames to a model that is yet to be lit. Without a frame it stays as it is.
    pub(crate) fn animate(&mut self, primary: Option<&AnimFrame>, secondary: Option<&AnimFrame>, mask: &[i32]) {
        if primary.is_none() {
            return;
        }
        let (faces, groups) = (self.faces.len(), self.vertex_groups.clone());
        Rig {
            x: &mut Arc::make_mut(&mut self.x)[..],
            y: &mut Arc::make_mut(&mut self.y)[..],
            z: &mut Arc::make_mut(&mut self.z)[..],
            alpha: Some(&mut Arc::make_mut(self.alpha.get_or_insert_with(|| Arc::new(vec![0; faces])))[..]),
            vertices: groups.as_deref(),
            faces: self.face_groups.as_deref(),
        }
        .animate(primary, secondary, mask);
    }
}
