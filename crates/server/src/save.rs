//! What is kept of a player between visits, in the `.sav` files of the original server.

use crate::{
    inventory::{Inventory, Item},
    stats,
    types::{Error, Scope, Types, kind},
};
use lc_io::{Reader, Writer, crc32};

const MAGIC: i32 = 0x2004;
const VERSION: i32 = 7;

/// How much a player wants to hear from others. The numbers are those of the protocol.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ChatModes {
    pub public: i32,
    pub private: i32,
    pub trade: i32,
}

#[derive(Clone, Debug)]
pub struct Character {
    pub x: i32,
    pub z: i32,
    pub level: i32,
    /// Hair, beard, body, arms, hands, legs and feet, or -1 for none.
    pub body: [i32; 7],
    pub colours: [i32; 5],
    pub gender: i32,
    /// Of 10000.
    pub energy: i32,
    /// In ticks.
    pub playtime: i32,
    pub xp: [i32; stats::COUNT],
    pub base: [u8; stats::COUNT],
    pub levels: [u8; stats::COUNT],
    pub vars: Vec<i32>,
    /// In the order that they were first used in.
    pub invs: Vec<Inventory>,
    pub afk_zones: [i32; 2],
    pub last_afk_zone: i32,
    pub chat: ChatModes,
    /// In milliseconds since 1970, or 0.
    pub last_login: i64,
}

impl Character {
    /// Somebody new, on Tutorial Island.
    pub fn new(types: &Types) -> Self {
        let (mut xp, mut base) = ([0; stats::COUNT], [1; stats::COUNT]);
        (xp[stats::HITPOINTS], base[stats::HITPOINTS]) = (stats::xp_of(10), 10);
        Character {
            x: 3094,
            z: 3106,
            level: 0,
            body: [0, 10, 18, 26, 33, 36, 42],
            colours: [0; 5],
            gender: 0,
            energy: 10000,
            playtime: 0,
            xp,
            base,
            levels: base,
            vars: types.varps.iter().map(|(_, v)| if matches!(v.kind, kind::INT | kind::STRING) { 0 } else { -1 }).collect(),
            invs: Vec::new(),
            afk_zones: [0; 2],
            last_afk_zone: 0,
            chat: ChatModes::default(),
            last_login: 0,
        }
    }

    /// Something of the player's own. Shared inventories belong to the world.
    pub fn inv(&mut self, types: &Types, kind: i32) -> &mut Inventory {
        let at = self.invs.iter().position(|i| i.kind == kind).unwrap_or_else(|| {
            self.invs.push(Inventory::new(types, kind));
            self.invs.len() - 1
        });
        &mut self.invs[at]
    }

    /// Whether a file is a save at all, undamaged and not from a later version.
    pub fn verify(data: &[u8]) -> bool {
        let mut r = Reader::new(data);
        if r.g2() != MAGIC || r.g2() > VERSION || data.len() < 8 {
            return false;
        }
        let (body, sum) = data.split_at(data.len() - 4);
        Reader::new(sum).g4() == crc32(body)
    }

    /// How long somebody played, and their experience, without anything of the content. For saves that are whole.
    pub fn progress(data: &[u8]) -> (i32, [i32; stats::COUNT]) {
        let mut r = Reader::new(data);
        r.g2();
        let version = r.g2();
        // Where they are, and how they look.
        for _ in 0..2 + 2 + 1 + 7 + 5 + 1 + 2 {
            r.g1();
        }
        let playtime = if version >= 2 { r.g4() } else { r.g2() };
        let xp = std::array::from_fn(|_| {
            let xp = r.g4();
            r.g1();
            xp
        });
        (playtime, xp)
    }

    pub fn load(types: &Types, data: &[u8]) -> Result<Self, Error> {
        let mut c = Character::new(types);
        if data.len() < 2 {
            return Ok(c);
        }
        if !Self::verify(data) {
            return Err("the save is damaged, or from a later version".into());
        }
        let mut r = Reader::new(&data[..data.len() - 4]);
        r.g2();
        let version = r.g2();
        (c.x, c.z, c.level) = (r.g2(), r.g2(), r.g1());
        c.body = std::array::from_fn(|_| match r.g1() {
            255 => -1,
            part => part,
        });
        c.colours = std::array::from_fn(|_| r.g1());
        c.gender = r.g1();
        c.energy = r.g2();
        c.playtime = if version >= 2 { r.g4() } else { r.g2() };
        for stat in 0..stats::COUNT {
            c.xp[stat] = r.g4();
            c.base[stat] = stats::level_of(c.xp[stat]);
            c.levels[stat] = r.g1() as u8;
        }
        for i in 0..r.g2() {
            let (id, value) = if version >= 7 { (r.g2(), varint(&mut r)) } else { (i, r.g4()) };
            if let Some(var) = c.vars.get_mut(id as usize) {
                *var = value;
            }
        }
        for _ in 0..r.g1() {
            let id = r.g2();
            let t = types.invs.get(id).ok_or_else(|| format!("the save has an inventory {id} that this server does not know"))?;
            let size = if version >= 5 { r.g2() } else { t.size };
            let mut inv = (t.scope == Scope::Perm).then(|| c.inv(types, id));
            for slot in 0..size {
                let obj = r.g2() - 1;
                if obj == -1 {
                    continue;
                }
                let count = match r.g1() {
                    255 => r.g4(),
                    count => count,
                };
                if let Some(inv) = &mut inv {
                    inv.set(slot as usize, Some(Item { obj, count }));
                }
            }
        }
        if version >= 3 {
            for i in 0..r.g1() {
                let zone = r.g4();
                if let Some(at) = c.afk_zones.get_mut(i as usize) {
                    *at = zone;
                }
            }
            c.last_afk_zone = r.g2();
        }
        if version >= 4 {
            let modes = r.g1();
            c.chat = ChatModes { public: modes >> 4 & 3, private: modes >> 2 & 3, trade: modes & 3 };
        }
        if version >= 6 {
            c.last_login = r.g8();
        }
        if r.overrun() { Err("the save is cut short".into()) } else { Ok(c) }
    }

    pub fn save(&self, types: &Types) -> Vec<u8> {
        let mut w = Writer::default();
        [MAGIC, VERSION, self.x, self.z].into_iter().for_each(|v| w.p2(v));
        w.p1(self.level);
        self.body.iter().chain(&self.colours).for_each(|&v| w.p1(v));
        w.p1(self.gender);
        w.p2(self.energy);
        w.p4(self.playtime);
        for stat in 0..stats::COUNT {
            w.p4(self.xp[stat]);
            w.p1(self.levels[stat] as i32);
        }
        let kept: Vec<(i32, i32)> = types.varps.iter().map(|(id, v)| (id, v.scope, self.vars[id as usize])).filter(|v| v.1 == Scope::Perm && v.2 != 0).map(|v| (v.0, v.2)).collect();
        w.p2(kept.len() as i32);
        for (id, value) in kept {
            w.p2(id);
            put_varint(&mut w, value);
        }
        let invs: Vec<&Inventory> = self.invs.iter().filter(|i| types.invs.at(i.kind).scope == Scope::Perm).collect();
        w.p1(invs.len() as i32);
        for inv in invs {
            w.p2(inv.kind);
            w.p2(inv.size() as i32);
            for item in inv.slots() {
                let Some(item) = item else {
                    w.p2(0);
                    continue;
                };
                w.p2(item.obj + 1);
                w.p1(item.count.min(255));
                if item.count >= 255 {
                    w.p4(item.count);
                }
            }
        }
        w.p1(self.afk_zones.len() as i32);
        self.afk_zones.iter().for_each(|&z| w.p4(z));
        w.p2(self.last_afk_zone);
        w.p1(self.chat.public << 4 | self.chat.private << 2 | self.chat.trade);
        w.p8(self.last_login);
        let sum = crc32(&w.data);
        w.p4(sum);
        w.data
    }
}

/// Seven bits at a time, the highest first.
fn varint(r: &mut Reader) -> i32 {
    let mut v = 0;
    loop {
        let byte = r.g1();
        v = v << 7 | byte & 0x7f;
        if byte & 0x80 == 0 {
            return v;
        }
    }
}

fn put_varint(w: &mut Writer, v: i32) {
    for shift in [28, 21, 14, 7] {
        if v as u32 >> shift != 0 {
            w.p1((v as u32 >> shift) as i32 & 0x7f | 0x80);
        }
    }
    w.p1(v & 0x7f);
}
