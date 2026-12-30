//! Experience and levels. Experience is counted in tenths.

use std::sync::LazyLock;

pub const COUNT: usize = 21;
/// Whether there is such a skill at all. Two of them are only placeholders.
pub fn exists(stat: usize) -> bool {
    stat < COUNT && stat != 18 && stat != 19
}
pub const ATTACK: usize = 0;
pub const DEFENCE: usize = 1;
pub const STRENGTH: usize = 2;
pub const HITPOINTS: usize = 3;
pub const RANGED: usize = 4;
pub const PRAYER: usize = 5;
pub const MAGIC: usize = 6;
pub const AGILITY: usize = 16;
/// 18 and 19 were never used.
pub const NAMES: [&str; COUNT] = [
    "attack", "defence", "strength", "hitpoints", "ranged", "prayer", "magic", "cooking", "woodcutting", "fletching", "fishing", "firemaking",
    "crafting", "smithing", "mining", "herblore", "agility", "thieving", "stat18", "stat19", "runecraft",
];
/// The most experience there is.
pub const MAX_XP: i32 = 2_000_000_000;

/// What level 2 and those after it take.
static TABLE: LazyLock<[i32; 98]> = LazyLock::new(|| {
    let mut points = 0;
    std::array::from_fn(|i| {
        let level = (i + 1) as f64;
        points += (level + 2f64.powf(level / 7.0) * 300.0).floor() as i32;
        points / 4 * 10
    })
});

pub fn level_of(xp: i32) -> u8 {
    TABLE.partition_point(|&needed| needed <= xp) as u8 + 1
}

pub fn xp_of(level: u8) -> i32 {
    if level < 2 { 0 } else { TABLE[(level as usize).min(99) - 2] }
}

pub fn combat_level(base: &[u8; COUNT]) -> i32 {
    let level = |stat: usize| base[stat] as i32;
    let own = 0.25 * f64::from(level(DEFENCE) + level(HITPOINTS) + level(PRAYER) / 2);
    let melee = 0.325 * f64::from(level(ATTACK) + level(STRENGTH));
    let shooting = |stat| 0.325 * f64::from(level(stat) / 2 + level(stat));
    (own + melee.max(shooting(RANGED)).max(shooting(MAGIC))).floor() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        assert_eq!((level_of(0), level_of(829), level_of(830)), (1, 1, 2));
        assert_eq!((xp_of(10), xp_of(99)), (11540, 130_344_310));
        assert_eq!((level_of(130_344_309), level_of(130_344_310), level_of(MAX_XP)), (98, 99, 99));
        let mut base = [1; COUNT];
        base[HITPOINTS] = 10;
        assert_eq!(combat_level(&base), 3);
        assert_eq!(combat_level(&[99; COUNT]), 126);
    }
}
