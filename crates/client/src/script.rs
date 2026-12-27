//! The small programs that tie interface components to session state: "attack level", "coins in the
//! bank", "this spell can be cast".

use crate::{Game, game::XP};
use lc_cache::{config::Configs, interface::Component};

/// Skills that count towards the total level.
const USED: [bool; 25] = {
    let mut used = [false; 25];
    let mut i = 0;
    while i < 18 {
        used[i] = true;
        i += 1;
    }
    used[20] = true;
    used
};

/// Stands for "has one", and for values too long to show.
pub(crate) const MANY: i32 = 999_999_999;

#[derive(Clone, Copy)]
enum Operator {
    Add,
    Subtract,
    Divide,
    Multiply,
}

impl Game {
    /// Runs one script of a component. -2 if there is no such script, -1 if it is broken.
    pub fn component_value(&self, config: &Configs, component: &Component, script: usize) -> i32 {
        component.scripts.get(script).map_or(-2, |s| self.run_script(config, s).unwrap_or(-1))
    }

    /// Whether a component shows its active look: a pressed button, a spell that can be cast.
    pub fn is_component_active(&self, config: &Configs, component: &Component) -> bool {
        !component.conditions.is_empty()
            && component.conditions.iter().enumerate().all(|(i, c)| {
                let (value, operand) = (self.component_value(config, component, i), c.operand as i32);
                match c.comparator {
                    2 => value < operand,
                    3 => value > operand,
                    4 => value != operand,
                    _ => value == operand,
                }
            })
    }

    fn run_script(&self, config: &Configs, script: &[u16]) -> Option<i32> {
        let mut words = script.iter().copied();
        let (mut sum, mut operator) = (0i32, Operator::Add);
        loop {
            // The end has to be marked.
            let opcode = words.next()?;
            let mut arg = || words.next().map(usize::from);
            let value = match opcode {
                0 => return Some(sum),
                1 => self.stats.get(arg()?)?.level as i32,
                2 => self.stats.get(arg()?)?.base as i32,
                3 => self.stats.get(arg()?)?.xp,
                4 => {
                    let (component, obj) = (arg()?, arg()?);
                    self.held(config, component, obj).fold(0, i32::wrapping_add)
                }
                5 => *self.varps.get(arg()?)?,
                6 => *XP.get((self.stats.get(arg()?)?.base as usize).checked_sub(1)?)?,
                7 => self.varps.get(arg()?)?.wrapping_mul(100) / 46875,
                8 => self.me.appearance.as_ref().map_or(0, |a| a.combat_level as i32),
                9 => self.stats.iter().zip(USED).filter(|s| s.1).map(|s| s.0.base as i32).sum(),
                10 => {
                    let (component, obj) = (arg()?, arg()?);
                    if self.held(config, component, obj).next().is_some() { MANY } else { 0 }
                }
                11 => self.run_energy as i32,
                12 => self.run_weight,
                13 => {
                    let varp = *self.varps.get(arg()?)?;
                    varp >> (arg()? & 31) & 1
                }
                14 => {
                    let bits = config.varbits.get(arg()?)?;
                    bits.extract(*self.varps.get(bits.basevar as usize)?)
                }
                15..=17 => {
                    operator = [Operator::Subtract, Operator::Divide, Operator::Multiply][opcode as usize - 15];
                    continue;
                }
                18 => self.me.entity.tile().0,
                19 => self.me.entity.tile().1,
                20 => arg()? as i32,
                _ => 0,
            };
            sum = match std::mem::replace(&mut operator, Operator::Add) {
                Operator::Add => sum.wrapping_add(value),
                Operator::Subtract => sum.wrapping_sub(value),
                Operator::Divide if value == 0 => sum,
                Operator::Divide => sum.wrapping_div(value),
                Operator::Multiply => sum.wrapping_mul(value),
            };
        }
    }

    /// Counts of each stack of an object in an inventory. Members' objects don't exist elsewhere.
    fn held(&self, config: &Configs, component: usize, obj: usize) -> impl Iterator<Item = i32> {
        let exists = config.objs.get(obj).is_some_and(|o| self.members || !o.members);
        let slots = if exists { self.ui.inventory(component as u16) } else { &[] };
        slots.iter().flatten().filter(move |i| i.id as usize == obj).map(|i| i.count)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Appearance, Credentials, Item, Options, Session, Stat};
    use lc_cache::{Archives, Assets};
    use std::{fmt::Write, sync::Arc};

    /// Compares every script in the game with the reference client, on a made-up state.
    #[test]
    fn golden_scripts() {
        let pack = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.harness/engine/data/pack/client/");
        let read = |name: &str| std::fs::read(format!("{pack}{name}"));
        let (Ok(config), Ok(interface), Ok(versionlist)) = (read("config"), read("interface"), read("versionlist")) else {
            return eprintln!("skipped: no {pack}");
        };
        let assets = Arc::new(Assets::new(Archives { checksums: [0; 9], config, interface, versionlist, wordenc: None }).unwrap());
        let mut session = Session::new(assets.clone(), Credentials { username: "a".into(), password: "b".into() }, Options::default());
        let game = &mut *session.game;

        game.members = true;
        (game.run_energy, game.run_weight) = (77, -12);
        for (i, s) in game.stats.iter_mut().enumerate() {
            *s = Stat { xp: i as i32 * 12_345, level: (i * 7 % 99 + 1) as u8, base: (i * 13 % 99 + 1) as u8 };
        }
        for (i, v) in game.varps.iter_mut().enumerate() {
            *v = (i as i32).wrapping_mul(0x9e37_79b1u32 as i32);
        }
        game.me.entity.teleport(true, (3222, 3218), &assets.config);
        let appearance = Appearance {
            name: String::new(), gender: 0, headicons: 0, worn: [0; 12], transmog: None, colours: [0; 5],
            anims: Default::default(), combat_level: 88, skill_level: 0, team: 0,
        };
        game.me.appearance = Some(Arc::new(appearance));
        // Every object that scripts look for is in place, unless another took the slot.
        for script in assets.interfaces.iter().flat_map(|(_, c)| &c.scripts) {
            let mut i = 0;
            while i < script.len() {
                if let [4 | 10, component, obj, ..] = script[i..] {
                    let slots = assets.interfaces.get(component).map_or(0, |c| c.slots());
                    if slots > 0 {
                        let inv = game.ui.inventories.entry(component).or_insert_with(|| vec![None; slots].into());
                        inv[obj as usize % slots] = Some(Item { id: obj, count: obj as i32 % 1000 + 1 });
                    }
                }
                i += match script[i] {
                    4 | 10 | 13 => 3,
                    1..=3 | 5..=7 | 14 | 20 => 2,
                    _ => 1,
                };
            }
        }

        let (mut lines, mut count) = (String::new(), 0);
        for (id, c) in assets.interfaces.iter().filter(|(_, c)| !c.scripts.is_empty()) {
            write!(lines, "{id} {}", game.is_component_active(&assets.config, c) as u8).unwrap();
            for i in 0..c.scripts.len() {
                write!(lines, " {}", game.component_value(&assets.config, c, i)).unwrap();
            }
            lines.push('\n');
            count += 1;
        }
        if let Ok(dir) = std::env::var("DUMP") {
            std::fs::write(format!("{dir}/scripts.rs.txt"), &lines).unwrap();
        }
        let want = include_str!("../tests/golden.txt").lines().find(|l| l.starts_with("scripts")).unwrap();
        assert_eq!(format!("scripts {count} {:08x}", lc_io::crc32(lines.as_bytes())), want);
    }
}
