//! Where the scene is seen from: orbiting the player, or wherever the server puts the camera.

use lc_client::{CameraTarget, Game};
use lc_render::{Relief, cos, sin};

const LINK_BELOW: u8 = 2;
const REMOVE_ROOF: u8 = 4;
const SIZE: i32 = 104;

/// Units of a full turn (2048) per radian, as the original rounds it.
const TURN: f64 = 325.949;

/// A place to look from, in 128ths of a tile within the build area. Up is negative.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Eye {
    pub at: [i32; 3],
    pub pitch: i32,
    pub yaw: i32,
}

impl Eye {
    /// Looks at a point from a distance.
    fn orbit(pitch: i32, yaw: i32, target: [i32; 3], distance: i32) -> Self {
        let (up, turn) = ((2048 - pitch) & 0x7ff, (2048 - yaw) & 0x7ff);
        let y = -distance.wrapping_mul(sin(up)) >> 16;
        let z = distance.wrapping_mul(cos(up)) >> 16;
        let (x, z) = (z.wrapping_mul(sin(turn)) >> 16, z.wrapping_mul(cos(turn)) >> 16);
        Eye { at: [target[0] - x, target[1] - y, target[2] - z], pitch, yaw }
    }

    /// Where a point shows on the canvas of the scene. `None` behind the camera.
    pub fn project(&self, [x, y, z]: [i32; 3]) -> Option<(i32, i32)> {
        let [dx, dy, dz] = [x - self.at[0], y - self.at[1], z - self.at[2]];
        let turn = |a: i32, b: i32, angle: i32| {
            let (sin, cos) = (sin(angle), cos(angle));
            let mix = |p: i32, q: i32| p.wrapping_mul(sin).wrapping_add(q.wrapping_mul(cos)) >> 16;
            (mix(b, a), mix(-a, b))
        };
        let (dx, dz) = turn(dx, dz, self.yaw);
        let (dz, dy) = turn(dz, dy, self.pitch);
        (dz >= 50).then(|| (256 + (dx << 9) / dz, 167 + (dy << 9) / dz))
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Shake {
    /// As the server sent it: random range, amplitude and rate.
    kind: Option<(u8, u8, u8)>,
    cycle: i32,
}

/// Keys that turn the camera: -1, 0 or 1 for each direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Steer {
    pub yaw: i32,
    pub pitch: i32,
}

/// A value that wanders between two bounds, a step at a time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Wander {
    at: i32,
    step: i32,
}

/// How far the original moves the camera and the map from where they belong. It does so to upset programs that
/// expect everything at the same place of the screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Drift {
    /// East, north, yaw, and then angle and size of the map.
    parts: [Wander; 5],
    cycle: i32,
    /// Stays as it is.
    held: bool,
}

/// Lowest and highest value and size of a step for each part.
const DRIFTS: [(i32, i32, i32); 5] = [(-50, 50, 2), (-55, 55, 2), (-40, 40, 1), (-60, 60, 2), (-20, 10, 1)];
/// Cycles between two steps.
const DRIFT_CYCLES: i32 = 500;

impl Drift {
    fn new(random: &mut dyn FnMut() -> f64) -> Self {
        Drift { parts: DRIFTS.map(|(low, high, step)| Wander { at: (random() * (high - low) as f64) as i32 + low, step }), cycle: 0, held: false }
    }

    pub fn hold(parts: [i32; 5]) -> Self {
        Drift { parts: parts.map(|at| Wander { at, step: 0 }), cycle: 0, held: true }
    }

    fn step(&mut self, random: &mut dyn FnMut() -> f64) {
        if self.held {
            return;
        }
        self.cycle += 1;
        if self.cycle <= DRIFT_CYCLES {
            return;
        }
        self.cycle = 0;
        // The camera and the map each throw their own dice, with one bit for each part.
        let bits = (random() * 8.0) as u32 | ((random() * 8.0) as u32) << 3;
        for (i, (part, (low, high, step))) in self.parts.iter_mut().zip(DRIFTS).enumerate() {
            part.at += part.step * (bits >> i & 1) as i32;
            if part.at < low {
                part.step = step;
            } else if part.at > high {
                part.step = -step;
            }
        }
    }

    fn at(&self, part: usize) -> i32 {
        self.parts[part].at
    }

    /// How far the map is turned from the camera, and how much larger it is in 256ths.
    pub fn map(&self) -> (i32, i32) {
        (self.at(3), self.at(4))
    }
}

pub(crate) struct Camera {
    /// Not there before the first cycle, which also turns the camera a little.
    pub drift: Option<Drift>,
    /// What it orbits, in 128ths of a world tile. Trails behind the player.
    focus: (i32, i32),
    pub yaw: i32,
    pub pitch: i32,
    speed: Steer,
    /// Lowest pitch that keeps hills out of the way, in 256ths.
    lift: i32,
    pub steer: Steer,
    /// Where the server's camera is. Continues from wherever the orbit left it.
    eye: Eye,
    base: (i32, i32),
    look_at: CameraTarget,
    move_to: CameraTarget,
    shakes: [Shake; 5],
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            drift: None,
            focus: (0, 0),
            yaw: 0,
            pitch: 128,
            speed: Steer::default(),
            lift: 0,
            steer: Steer::default(),
            eye: Eye::default(),
            base: (0, 0),
            look_at: CameraTarget::default(),
            move_to: CameraTarget::default(),
            shakes: Default::default(),
        }
    }
}

/// Moves a value towards another by a fixed step and a share of the way.
fn approach(value: i32, goal: i32, rate: (u8, u8)) -> i32 {
    let (left, step) = (goal - value, rate.0 as i32 + (goal - value).abs() * rate.1 as i32 / 1000);
    if left.abs() <= step { goal } else { value + step * left.signum() }
}

fn rate(t: &CameraTarget) -> (u8, u8) {
    (t.speed, t.acceleration)
}

fn aim(t: &CameraTarget, level: u8, relief: &Relief) -> [i32; 3] {
    let (x, z) = (t.x as i32 * 128 + 64, t.z as i32 * 128 + 64);
    [x, relief.height_at(x, z, level) - t.height as i32, z]
}

impl Camera {
    /// Sets the drift, and goes there at once.
    pub fn hold(&mut self, drift: Drift) {
        (self.drift, self.focus) = (Some(drift), (0, 0));
    }

    /// Lets one cycle pass.
    pub fn step(&mut self, game: &Game, relief: &Relief, random: &mut dyn FnMut() -> f64) {
        match &mut self.drift {
            Some(drift) => drift.step(random),
            None => {
                self.drift = Some(Drift::new(random));
                self.yaw = ((random() * 20.0) as i32 - 10) & 0x7ff;
            }
        }
        // The build area may have moved.
        let (bx, bz) = game.base;
        self.eye.at[0] += (self.base.0 - bx) * 128;
        self.eye.at[2] += (self.base.1 - bz) * 128;
        self.base = game.base;
        self.follow(game, relief);
        for (shake, &kind) in self.shakes.iter_mut().zip(&game.camera.shake) {
            if shake.kind != kind {
                *shake = Shake { kind, cycle: 0 };
            }
            shake.cycle += 1;
        }
        if game.camera.cinematic {
            self.obey(game, relief);
        } else {
            (self.look_at, self.move_to) = Default::default();
        }
    }

    fn follow(&mut self, game: &Game, relief: &Relief) {
        let (x, z) = game.me.entity.motion().fine;
        let drift = self.drift.unwrap_or_default();
        let (x, z) = (x + drift.at(0), z + drift.at(1));
        let trail = |from: i32, to: i32| from + (to - from) / 16;
        self.focus = if (self.focus.0 - x).abs() > 500 || (self.focus.1 - z).abs() > 500 { (x, z) } else { (trail(self.focus.0, x), trail(self.focus.1, z)) };

        let faster = |speed: i32, steer: i32, top: i32| if steer == 0 { speed / 2 } else { speed + (top * steer - speed) / 2 };
        self.speed = Steer { yaw: faster(self.speed.yaw, self.steer.yaw, 24), pitch: faster(self.speed.pitch, self.steer.pitch, 12) };
        self.yaw = (self.yaw + self.speed.yaw / 2) & 0x7ff;
        self.pitch = (self.pitch + self.speed.pitch / 2).clamp(128, 383);

        let (x, z) = (self.focus.0 - game.base.0 * 128, self.focus.1 - game.base.1 * 128);
        let ground = relief.height_at(x, z, game.level);
        let (tx, tz) = (x >> 7, z >> 7);
        let mut rise = 0;
        if (4..100).contains(&tx) && (4..100).contains(&tz) {
            for x in tx - 4..=tx + 4 {
                for z in tz - 4..=tz + 4 {
                    // Bridges are stored one level up.
                    let level = game.level.min(3) as usize;
                    let level = level + (level < 3 && relief.flags.get(1, x, z) & LINK_BELOW != 0) as usize;
                    rise = rise.max(ground - relief.heights.get(level, x, z));
                }
            }
        }
        let lift = (rise * 192).clamp(32768, 98048);
        self.lift += if lift > self.lift { (lift - self.lift) / 24 } else { (lift - self.lift) / 80 };
    }

    /// Follows the server's directions.
    fn obey(&mut self, game: &Game, relief: &Relief) {
        let (look_at, move_to) = (game.camera.look_at, game.camera.move_to);
        let goal = aim(&move_to, game.level, relief);
        if move_to != self.move_to && move_to.acceleration >= 100 {
            self.eye.at = goal;
        }
        for (at, goal) in self.eye.at.iter_mut().zip(goal) {
            *at = approach(*at, goal, rate(&move_to));
        }

        let [x, y, z] = aim(&look_at, game.level, relief);
        let (dx, dy, dz) = ((x - self.eye.at[0]) as f64, (y - self.eye.at[1]) as f64, (z - self.eye.at[2]) as f64);
        let distance = dx.hypot(dz).trunc();
        let pitch = ((dy.atan2(distance) * TURN) as i32 & 0x7ff).clamp(128, 383);
        let yaw = (dx.atan2(dz) * -TURN) as i32 & 0x7ff;
        if look_at != self.look_at && look_at.acceleration >= 100 {
            (self.eye.pitch, self.eye.yaw) = (pitch, yaw);
        }
        self.eye.pitch = approach(self.eye.pitch, pitch, rate(&look_at));
        // The short way round.
        let left = ((yaw - self.eye.yaw + 1024) & 0x7ff) - 1024;
        self.eye.yaw = approach(self.eye.yaw, self.eye.yaw + left, rate(&look_at)) & 0x7ff;
        (self.look_at, self.move_to) = (look_at, move_to);
    }

    /// Where to draw the scene from now, and the highest level to draw.
    pub fn eye(&mut self, game: &Game, relief: &Relief, random: &mut dyn FnMut() -> f64) -> (Eye, u8) {
        let (bx, bz) = game.base;
        let me = (game.me.entity.motion().fine.0 - bx * 128, game.me.entity.motion().fine.1 - bz * 128);
        let top = if game.camera.cinematic {
            let [x, y, z] = self.eye.at;
            let open = relief.height_at(x, z, game.level) - y >= 800;
            if open || !roofed(relief, game.level, x >> 7, z >> 7) { 3 } else { game.level }
        } else {
            let mut pitch = self.pitch.max(self.lift / 256);
            if let Some((_, amplitude, _)) = game.camera.shake[4] {
                pitch = pitch.max(amplitude as i32 + 128);
            }
            let ground = relief.height_at(me.0, me.1, game.level);
            let focus = [self.focus.0 - bx * 128, ground - 50, self.focus.1 - bz * 128];
            self.eye = Eye::orbit(pitch, (self.yaw + self.drift.unwrap_or_default().at(2)) & 0x7ff, focus, pitch * 3 + 600);
            top_level(relief, game.level, &self.eye, me)
        };
        let mut eye = self.eye;
        for (axis, shake) in self.shakes.iter().enumerate() {
            let Some((range, amplitude, rate)) = shake.kind else { continue };
            let wave = (shake.cycle as f64 * (rate as f64 / 100.0)).sin() * amplitude as f64;
            let jitter = (random() * (range as f64 * 2.0 + 1.0) - range as f64 + wave) as i32;
            match axis {
                0..=2 => eye.at[axis] += jitter,
                3 => eye.yaw = (eye.yaw + jitter) & 0x7ff,
                _ => eye.pitch = (eye.pitch + jitter).clamp(128, 383),
            }
        }
        (eye, top)
    }
}

fn roofed(relief: &Relief, level: u8, x: i32, z: i32) -> bool {
    (0..SIZE).contains(&x) && (0..SIZE).contains(&z) && relief.flags.get(level.min(3) as usize, x, z) & REMOVE_ROOF != 0
}

/// Leaves out higher levels if there is a roof over the player or between them and the camera.
fn top_level(relief: &Relief, level: u8, eye: &Eye, me: (i32, i32)) -> u8 {
    let (px, pz) = (me.0 >> 7, me.1 >> 7);
    let mut hidden = roofed(relief, level, px, pz);
    if eye.pitch < 310 {
        let (mut x, mut z) = (eye.at[0] >> 7, eye.at[2] >> 7);
        hidden |= roofed(relief, level, x, z);
        let (dx, dz) = ((px - x).abs(), (pz - z).abs());
        let along_x = dx > dz;
        let slope = dx.min(dz) * 65536 / dx.max(dz).max(1);
        let mut slide = 32768;
        for _ in 0..dx.max(dz) {
            let mut advance = |on_x: bool| {
                if on_x {
                    x += (px - x).signum();
                } else {
                    z += (pz - z).signum();
                }
                hidden |= roofed(relief, level, x, z);
            };
            advance(along_x);
            slide += slope;
            if slide >= 65536 {
                slide -= 65536;
                advance(!along_x);
            }
        }
    }
    if hidden { level } else { 3 }
}

#[cfg(test)]
mod tests {
    use super::{DRIFTS, Drift, Eye, approach};

    #[test]
    fn drifts_within_bounds() {
        let mut random = crate::noise();
        let mut drift = Drift::new(&mut random);
        let mut seen = [(0, 0); 5];
        for _ in 0..501 * 2000 {
            drift.step(&mut random);
            for (i, (low, high)) in seen.iter_mut().enumerate() {
                (*low, *high) = ((*low).min(drift.at(i)), (*high).max(drift.at(i)));
            }
        }
        for ((low, high), (least, most, step)) in seen.into_iter().zip(DRIFTS) {
            assert!((least - step..=least).contains(&low) && (most..=most + step).contains(&high), "{low} {high}");
        }
        let mut held = Drift::hold([1, 2, 3, 4, 5]);
        (0..2000).for_each(|_| held.step(&mut || 0.99));
        assert_eq!((held.map(), held.at(0)), ((4, 5), 1));
    }

    #[test]
    fn looks_at_the_target() {
        for (pitch, yaw) in [(128, 0), (200, 700), (383, 1500)] {
            let eye = Eye::orbit(pitch, yaw, [5000, -300, 6000], 1200);
            let (x, y) = eye.project([5000, -300, 6000]).unwrap();
            assert!((x - 256).abs() <= 2 && (y - 167).abs() <= 2, "{pitch} {yaw}: {x} {y}");
            assert_eq!(eye.project([5000 + 2 * (eye.at[0] - 5000), -300 + 2 * (eye.at[1] + 300), 6000 + 2 * (eye.at[2] - 6000)]), None);
        }
    }

    #[test]
    fn approaches_without_overshooting() {
        assert_eq!([approach(0, 1000, (10, 100)), approach(1000, 0, (10, 100)), approach(5, 0, (10, 0)), approach(7, 7, (0, 0))], [110, 890, 0, 7]);
    }
}
