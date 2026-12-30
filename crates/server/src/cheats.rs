//! What staff can do by typing it after `::`.

use crate::{
    coord::{self, Coord},
    ground::Form,
    npc::Npc,
    orders::{self, Order},
    route::{Area, flag},
    stats,
    types::{BlockWalk, Val},
    walker::{Pathing, PlayerId, Target},
    world::World,
};
use std::time::Duration;

const BUSY: &str = "Please finish what you are doing first.";
/// How long what is put somewhere by hand stays there.
const STAY: i32 = 500;

/// As much of a number as there is at the start of a text.
fn number(text: Option<&str>) -> Option<i64> {
    let text = text?.trim_start();
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let len = digits.bytes().take_while(u8::is_ascii_digit).count().min(18);
    let value: i64 = digits[..len].parse().ok()?;
    Some(if text.starts_with('-') { -value } else { value })
}
fn number_or(text: Option<&str>, or: i32) -> i32 {
    number(text).map_or(or, |n| n.clamp(i32::MIN.into(), i32::MAX.into()) as i32)
}
fn stat_named(name: &str) -> Option<usize> {
    stats::NAMES.iter().position(|&n| n == name)
}

impl World {
    /// Stops what a player is doing, so that something can be done with them. False if that is not possible now.
    fn take_aside(&mut self, id: PlayerId) -> bool {
        self.close_modal(id, true);
        if !self.can_access(id) {
            return false;
        }
        self.players[id].forget_target();
        self.players[id].unset_map_flag();
        true
    }
    fn tell(&mut self, id: PlayerId, text: impl AsRef<str>) {
        self.players[id].message(text.as_ref());
    }
    /// Somebody else, by name.
    fn other(&mut self, id: PlayerId, name: &str) -> Option<PlayerId> {
        let other = self.player_named(name);
        if other.is_none() {
            self.tell(id, format!("{name} is not logged in."));
        }
        other
    }

    pub(crate) fn cheat(&mut self, id: PlayerId, input: &str) -> Option<()> {
        if input.chars().count() > 80 {
            return None;
        }
        let lower = input.to_lowercase();
        let mut words = lower.split(' ');
        let name = words.next().filter(|n| !n.is_empty())?;
        let args: Vec<&str> = words.collect();
        let staff = self.players[id].staff;
        if staff >= 2 {
            self.log(id, orders::MODERATOR, format!("Ran cheat {input}"));
        }
        let live = self.config.production;
        if staff >= 4 && !live {
            if let Some(script) = name.strip_prefix(self.config.debug_char.as_str()) {
                self.debug_script(id, script, &args, input)?;
            }
            self.developer(id, name, &args)?;
        }
        if staff >= 3 {
            self.admin(id, name, &args, live)?;
            if live && name == "broadcast" {
                let text = input[name.len()..].trim_start_matches(' ').to_owned();
                self.broadcast(&text);
            }
        }
        if staff >= 2 {
            self.moderator(id, name, &args, live)?;
        }
        Some(())
    }

    /// Runs a `[debugproc]`, with arguments by name.
    fn debug_script(&mut self, id: PlayerId, name: &str, args: &[&str], input: &str) -> Option<()> {
        let script = self.scripts.by_name(&format!("[debugproc,{name}]"))?.clone();
        let types = self.types.clone();
        let mut args = args.iter().copied();
        let mut values = Vec::new();
        for &kind in &script.params {
            if kind == b'c' {
                // A coordinate is taken from the whole text, such as `~tele 0_50_50_22_22`.
                let start = input.find(' ').map_or("", |at| &input[at..]);
                let parts: Vec<i32> = start.split('_').map(|p| number_or(Some(p), 0)).collect();
                let [level, mx, mz, x, z] = parts[..] else { return None };
                args.next();
                values.push(Val::Int(coord::pack(level, (mx << 6) + x, (mz << 6) + z)));
                continue;
            }
            let arg = if matches!(kind, b's' | b'i' | b'o' | b'O' | b'n' | b'l' | b'A' | b'S' | b'v' | b'a' | b't' | b'K') { args.next() } else { None };
            let word = arg.unwrap_or_default();
            values.push(match kind {
                b's' => Val::Str(word.into()),
                b'i' => Val::Int(number_or(arg, 0)),
                b'o' | b'O' => Val::Int(types.objs.id(word).unwrap_or(-1)),
                b'n' => Val::Int(types.npcs.id(word).unwrap_or(-1)),
                b'l' => Val::Int(types.locs.id(word).unwrap_or(-1)),
                b'A' => Val::Int(types.seqs.id(word).unwrap_or(-1)),
                b'S' => Val::Int(stat_named(word)? as i32),
                b'v' => Val::Int(types.invs.id(word).unwrap_or(-1)),
                b'a' => Val::Int(types.component_ids.get(word).map_or(-1, |&c| c)),
                b't' => Val::Int(types.spotanims.id(word).unwrap_or(-1)),
                b'K' => Val::Int(types.idks.id(word).unwrap_or(-1)),
                _ => Val::Int(-1),
            });
        }
        self.play_new(id, &script, None, &values, false);
        Some(())
    }

    fn developer(&mut self, id: PlayerId, name: &str, args: &[&str]) -> Option<()> {
        match name {
            "reload" | "rebuild" => self.orders.push(Order::Reload { clear_shops: true }),
            "speed" => {
                if args.is_empty() {
                    self.tell(id, "Usage: ::speed <ms>");
                    return None;
                }
                let speed = number_or(args.first().copied(), 20);
                if speed < 20 {
                    self.tell(id, "::speed input was too low.");
                    return None;
                }
                self.pace = Duration::from_millis(speed as u64);
                self.tell(id, format!("World speed was changed to {speed}ms"));
            }
            "fly" => {
                let p = &mut self.players[id];
                p.pathing = if p.pathing == Pathing::Fly { Pathing::Smart } else { Pathing::Fly };
                let now = if p.pathing == Pathing::Fly { "fly" } else { "smart" };
                p.message(&format!("Changed move strategy: {now}"));
            }
            "naive" => {
                let p = &mut self.players[id];
                p.pathing = if p.pathing == Pathing::Naive { Pathing::Smart } else { Pathing::Naive };
                let now = if p.pathing == Pathing::Naive { "naive" } else { "smart" };
                p.message(&format!("Naive move strategy: {now}"));
            }
            "random" => self.players[id].afk_event = true,
            _ => {}
        }
        Some(())
    }

    /// Could ruin the economy of a world that people play on.
    fn admin(&mut self, id: PlayerId, name: &str, args: &[&str], live: bool) -> Option<()> {
        let types = self.types.clone();
        let arg = |i: usize| args.get(i).copied();
        match name {
            "setvar" | "getvar" => {
                let var = arg(0)?;
                let varbit = types.varbits.id(var);
                let varp = varbit.map(|b| types.varbits.at(b).varp).or_else(|| types.varps.id(var))?;
                let value = if name == "setvar" { Some(number_or(Some(arg(1)?), 0)) } else { None };
                if types.varps.at(varp).protect && (value.is_some() || varbit.is_some()) && !self.take_aside(id) {
                    self.tell(id, BUSY);
                    return None;
                }
                let p = &mut self.players[id];
                match (value, varbit) {
                    (Some(value), Some(varbit)) => p.set_varbit(&types, varbit, value),
                    (Some(value), None) => p.set_var(&types, varp, value),
                    _ => {}
                }
                let text = match value {
                    Some(value) => format!("set {var}: to {value}"),
                    None => format!("get {var}: {}", varbit.map_or_else(|| p.var(varp), |b| p.varbit(&types, b))),
                };
                p.message(&text);
            }
            "setvarother" if live => {
                let (who, var, value) = (arg(0)?, arg(1)?, number_or(Some(arg(2)?), 0));
                let other = self.other(id, who)?;
                let varp = types.varps.id(var)?;
                if types.varps.at(varp).protect && !self.take_aside(other) {
                    self.tell(id, format!("{who} is busy right now."));
                    return None;
                }
                self.players[other].set_var(&types, varp, value);
                let name = self.players[other].name.clone();
                self.tell(id, format!("set {var}: to {value} on {name}"));
            }
            "getvarother" if live => {
                let (who, var) = (arg(0)?, arg(1)?);
                let other = self.other(id, who)?;
                let value = self.players[other].var(types.varps.id(var)?);
                let name = self.players[other].name.clone();
                self.tell(id, format!("get {var}: {value} on {name}"));
            }
            "give" => self.give(id, arg(0)?, number_or(arg(1), 1).max(1))?,
            "givemany" => self.give(id, arg(0)?, 1000)?,
            "giveother" if live => {
                let (who, obj) = (arg(0)?, arg(1)?);
                let other = self.other(id, who)?;
                self.give(other, obj, number_or(arg(2), 1).max(1))?;
            }
            "givecrap" => {
                let members = self.config.members;
                let crap: Vec<i32> = types.objs.iter().filter(|(_, t)| (members || !t.members) && t.dummyitem == 0 && t.certtemplate == -1).map(|(id, _)| id).collect();
                let inv = types.invs.id("inv")?;
                for _ in 0..28 {
                    self.inv(id, inv)?.add(&types, *fastrand::choice(&crap)?, 1);
                }
            }
            "reboot" if live => self.shut_down_in(0),
            "slowreboot" if live => {
                let seconds = i64::from(number_or(Some(arg(0)?), 30));
                self.shut_down_in(((seconds * 1000 + 599).max(0) / 600).clamp(0, i32::MAX.into()) as i32);
            }
            // To see how clients get their connection back.
            "serverdrop" => {
                if let Some(socket) = &self.players[id].socket {
                    socket.line.close();
                }
            }
            "teleother" if live => {
                let who = arg(0)?;
                let other = self.other(id, who)?;
                if !self.take_aside(other) {
                    self.tell(id, format!("{who} is busy right now."));
                    return None;
                }
                let at = self.players[id].at;
                self.teleport_player(other, at, true);
            }
            "setstat" => self.set_level(id, stat_named(arg(0)?)?, number_or(Some(arg(1)?), 1)),
            "advancestat" => {
                let stat = stat_named(arg(0)?)?;
                let data = &mut self.players[id].data;
                (data.xp[stat], data.base[stat], data.levels[stat]) = (0, 1, 1);
                self.add_xp(id, stat, stats::xp_of(number_or(arg(1), 1).clamp(1, 99) as u8), false);
            }
            "minme" => (0..stats::COUNT).for_each(|stat| self.set_level(id, stat, if stat == stats::HITPOINTS { 10 } else { 1 })),
            "locadd" => {
                let kind = types.locs.id(arg(0)?)?;
                let at = self.players[id].at;
                self.ground.add_loc(at, Form { kind, shape: 10, angle: 0 }, STAY);
                self.tell(id, format!("Loc Added: {} (ID: {kind})", args[0]));
            }
            "npcadd" => {
                let npc = Npc::new(&types, self.players[id].at, types.npcs.id(arg(0)?)?, false);
                self.add_npc(npc, STAY);
            }
            "openmain" | "openoverlay" => {
                let com = *types.component_ids.get(arg(0)?)?;
                if i32::from(types.interfaces.get(com as usize)?.layer) != com {
                    return None;
                }
                if name == "openmain" {
                    self.players[id].open_main(com);
                } else {
                    self.players[id].open_overlay(&types, com);
                }
            }
            "closeoverlay" => self.players[id].open_overlay(&types, -1),
            _ => {}
        }
        Some(())
    }
    fn give(&mut self, id: PlayerId, obj: &str, count: i32) -> Option<()> {
        let types = self.types.clone();
        let obj = types.objs.id(obj)?;
        self.inv(id, types.invs.id("inv")?)?.add(&types, obj, count);
        Some(())
    }
    fn set_level(&mut self, id: PlayerId, stat: usize, level: i32) {
        let level = level.clamp(1, 99) as u8;
        let p = &mut self.players[id];
        (p.data.base[stat], p.data.levels[stat], p.data.xp[stat]) = (level, level, stats::xp_of(level));
        p.update_combat();
    }

    fn moderator(&mut self, id: PlayerId, name: &str, args: &[&str], live: bool) -> Option<()> {
        let arg = |i: usize| args.get(i).copied();
        match name {
            "getcoord" => {
                let at = self.players[id].at;
                self.tell(id, format!("{},{},{},{},{}", at.level, at.x >> 6, at.z >> 6, at.x & 63, at.z & 63));
            }
            "tele" => {
                let parts: Vec<&str> = arg(0)?.split(',').collect();
                if parts.len() < 3 {
                    return None;
                }
                if !self.take_aside(id) {
                    self.tell(id, BUSY);
                    return None;
                }
                let part = |i: usize, or: i32| number_or(parts.get(i).copied(), or);
                let (level, mx, mz, x, z) = (part(0, 0), part(1, 50), part(2, 50), part(3, 32), part(4, 32));
                if !(0..4).contains(&level) || [mx, mz].iter().any(|m| !(0..256).contains(m)) || [x, z].iter().any(|t| !(0..64).contains(t)) {
                    return None;
                }
                self.teleport_player(id, Coord { x: (mx << 6) + x, z: (mz << 6) + z, level }, true);
            }
            "teleto" if live => {
                let other = self.other(id, arg(0)?)?;
                if !self.take_aside(id) {
                    self.tell(id, BUSY);
                    return None;
                }
                let at = self.spot(Target::Player(other));
                self.teleport_player(id, Coord { x: at.area.x, z: at.area.z, level: at.level }, true);
            }
            "setvis" if live => self.set_visibility(id, arg(0)?)?,
            "ban" | "mute" if live => {
                if args.len() < 2 {
                    self.tell(id, format!("Usage: ::{name} <username> <minutes>"));
                    return None;
                }
                let minutes = number_or(arg(1), 60).max(0);
                let until = crate::now() + i64::from(minutes) * 60_000;
                let staff = self.players[id].name.clone();
                if name == "ban" { self.ban(&staff, args[0], until) } else { self.mute(&staff, args[0], until) }
                self.tell(id, format!("Player '{}' has been {}d for {minutes} minutes.", args[0], if name == "ban" { "banne" } else { "mute" }));
            }
            "kick" if live => {
                let Some(who) = arg(0) else {
                    self.tell(id, "Usage: ::kick <username>");
                    return None;
                };
                let text = if self.kick(who) { "has been kicked from the game" } else { "does not exist or is not logged in" };
                self.tell(id, format!("Player '{who}' {text}."));
            }
            _ => {}
        }
        Some(())
    }

    /// 0 for visible and 2 for hidden from everybody.
    fn set_visibility(&mut self, id: PlayerId, to: &str) -> Option<()> {
        let p = &mut self.players[id];
        if to == "1" {
            let text = format!("vis: 1 (not implemented - you are still on vis: {})", p.visibility);
            p.message(&text);
            return Some(());
        }
        let hidden = match to {
            "0" => false,
            "2" => true,
            _ => return None,
        };
        p.visibility = if hidden { 2 } else { 0 };
        p.block = if hidden { BlockWalk::None } else { BlockWalk::Player };
        let (area, level) = (Area::tile(p.at.x, p.at.z), p.at.level);
        p.message(&format!("vis: {to}"));
        self.ground.collision.change_area(area, level, if hidden { flag::NPC_OCC | flag::PLAYER_OCC } else { flag::PLAYER_OCC }, !hidden);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_at_the_start() {
        assert_eq!(["12abc", " -5", "+7", "x", ""].map(|t| number(Some(t))), [Some(12), Some(-5), Some(7), None, None]);
    }
}
