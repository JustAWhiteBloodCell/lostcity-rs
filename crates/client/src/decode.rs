//! Server packets.

use crate::{
    Appearance, Entity, Event, ExactMove, Friend, GroundItem, Hint, Item, LocChange, LocMotion, MapAnim, Message, MessageKind, ModelRef, Npc, Player, Projectile, Session,
    Stat, Target, Ui, Welcome,
    entity::Carried,
    game::{CameraTarget, level_for},
    prot::server::*,
};
use lc_cache::{Layer, Scene, interface::Kind};
use lc_io::{Reader, text};

type Result = std::result::Result<(), &'static str>;

/// A component or other id where 65535 means none.
fn id(r: &mut Reader) -> Option<u16> {
    u16::try_from(r.g2_opt()).ok()
}

fn item(r: &mut Reader) -> Option<Item> {
    let id = r.g2();
    let count = match r.g1() {
        255 => r.g4(),
        n => n,
    };
    (id > 0).then(|| Item { id: (id - 1) as u16, count })
}

fn camera_target(r: &mut Reader) -> CameraTarget {
    CameraTarget { x: r.g1() as u8, z: r.g1() as u8, height: r.g2() as u16, speed: r.g1() as u8, acceleration: r.g1() as u8 }
}

/// Five bits, two's complement.
fn offset(r: &mut Reader) -> i32 {
    (r.gbit(5) ^ 16) - 16
}

impl Session {
    pub(crate) fn decode(&mut self, opcode: u8, r: &mut Reader) -> Result {
        let g = &mut *self.game;
        let now = self.now;
        match opcode {
            IF_OPENCHAT => self.open(|ui, r| ui.open(None, None, id(r)), r),
            IF_OPENMAIN_SIDE => self.open(
                |ui, r| {
                    ui.open(id(r), id(r), None);
                    ui.count_dialog = false;
                },
                r,
            ),
            IF_CLOSE => self.open(
                |ui, _| {
                    ui.open(None, None, None);
                    ui.count_dialog = false;
                },
                r,
            ),
            IF_OPENMAIN => self.open(
                |ui, r| {
                    ui.open(id(r), None, None);
                    ui.count_dialog = false;
                },
                r,
            ),
            IF_OPENSIDE => self.open(
                |ui, r| {
                    ui.open(None, id(r), None);
                    ui.count_dialog = false;
                },
                r,
            ),
            IF_OPENOVERLAY => self.open(|ui, r| ui.overlay = id(r), r),
            TUT_OPEN => self.open(|ui, r| ui.tutorial = id(r), r),
            IF_SETICON => self.open(
                |ui, r| {
                    let component = id(r);
                    if let Some(tab) = ui.tabs.get_mut(r.g1() as usize) {
                        *tab = component;
                    }
                },
                r,
            ),
            IF_SHOWICON => g.ui.active_tab = r.g1() as u8,
            TUT_FLASH => {
                let tab = r.g1() as u8;
                g.ui.flashing_tab = Some(tab);
                if tab == g.ui.active_tab {
                    g.ui.active_tab = if tab == 3 { 1 } else { 3 };
                }
            }
            IF_SETCOLOUR => {
                let (component, c) = (r.g2(), r.g2());
                g.ui.entry(component).colour = Some((c >> 10 & 31) << 19 | (c >> 5 & 31) << 11 | (c & 31) << 3);
            }
            // What an assignment reads for its right side comes before what it reads for its left.
            IF_SETHIDE => {
                let component = r.g2();
                g.ui.entry(component).hide = Some(r.g1() == 1);
            }
            IF_SETOBJECT => {
                let (component, object, zoom) = (r.g2(), id(r), r.g2());
                g.ui.entry(component).model = Some(object.map_or(ModelRef::None, |id| ModelRef::Object { id, zoom }));
            }
            IF_SETMODEL => {
                let component = r.g2();
                g.ui.entry(component).model = Some(ModelRef::Model(r.g2() as u16));
            }
            IF_SETNPCHEAD => {
                let component = r.g2();
                g.ui.entry(component).model = Some(ModelRef::NpcHead(r.g2() as u16));
            }
            IF_SETPLAYERHEAD => g.ui.entry(r.g2()).model = Some(ModelRef::OwnHead),
            IF_SETANIM => {
                let component = r.g2();
                g.ui.entry(component).anim = Some(r.g2b());
            }
            IF_SETTEXT => {
                let component = r.g2();
                g.ui.entry(component).text = Some(r.gstr().into());
            }
            IF_SETPOSITION => {
                let component = r.g2();
                g.ui.entry(component).position = Some((r.g2b(), r.g2b()));
            }
            IF_SETSCROLLPOS => {
                let (component, pos) = (r.g2(), r.g2());
                if let Some(c) = self.assets.interfaces.get(component as usize)
                    && let Kind::Layer { scroll_height, .. } = c.kind
                {
                    g.ui.entry(component).scroll = Some(pos.min(scroll_height - c.height));
                }
            }
            P_COUNTDIALOG => {
                g.ui.count_dialog = true;
                self.events.push_back(Event::CountDialog);
            }

            UPDATE_INV_STOP_TRANSMIT => {
                let component = r.g2() as u16;
                g.ui.inventories.remove(&component);
                self.events.push_back(Event::Inventory(component));
            }
            UPDATE_INV_FULL => {
                let component = r.g2() as u16;
                let sent = (0..r.g2()).map(|_| item(r)).collect::<Vec<_>>();
                let slots = self.assets.interfaces.get(component).map_or(sent.len(), |c| c.slots());
                g.ui.inventories.insert(component, sent.into_iter().chain(std::iter::repeat(None)).take(slots).collect());
                self.events.push_back(Event::Inventory(component));
            }
            UPDATE_INV_PARTIAL => {
                let component = r.g2() as u16;
                let slots = self.assets.interfaces.get(component).map_or(0, |c| c.slots());
                let inventory = g.ui.inventories.entry(component).or_insert_with(|| vec![None; slots].into());
                while r.remaining() > 0 {
                    let (slot, item) = (r.gsmarts(), item(r));
                    if let Some(s) = inventory.get_mut(slot as usize) {
                        *s = item;
                    }
                }
                self.events.push_back(Event::Inventory(component));
            }

            CAM_LOOKAT => {
                g.camera.cinematic = true;
                g.camera.look_at = camera_target(r);
            }
            CAM_MOVETO => {
                g.camera.cinematic = true;
                g.camera.move_to = camera_target(r);
            }
            CAM_SHAKE => {
                let axis = r.g1();
                let shake = (r.g1() as u8, r.g1() as u8, r.g1() as u8);
                if let Some(a) = g.camera.shake.get_mut(axis as usize) {
                    *a = Some(shake);
                }
            }
            CAM_RESET => {
                g.camera.cinematic = false;
                g.camera.shake = [None; 5];
            }

            NPC_INFO => return self.npc_info(r),
            PLAYER_INFO => {
                self.player_info(r)?;
                self.game.awaiting_players = false;
                let g = &mut *self.game;
                let tile = g.me.entity.tile();
                (g.record.ticks, g.record.moved, g.record.tile) = (g.record.ticks + 1, tile != g.record.tile, tile);
                self.events.push_back(Event::Tick);
            }
            RESET_ANIMS => {
                g.me.entity.anim = -1;
                g.players.iter_mut().for_each(|p| p.entity.anim = -1);
                g.npcs.iter_mut().for_each(|n| n.entity.anim = -1);
            }

            MESSAGE_GAME => {
                let message = r.gstr();
                self.game_message(message);
            }
            MESSAGE_PRIVATE => {
                let (from, message, staff) = (r.g8(), r.g4(), r.g1() as u8);
                let body = r.gdata(r.remaining());
                let seen = g.private_ids.contains(&message) || staff <= 1 && g.ignores.contains(&from);
                if !seen {
                    if g.private_ids.len() == 100 {
                        g.private_ids.pop_front();
                    }
                    g.private_ids.push_back(message);
                    let kind = if (1..=3).contains(&staff) { MessageKind::StaffPrivateFrom(staff) } else { MessageKind::PrivateFrom };
                    self.message(kind, text::screen_name_of(from), self.assets.words.filter(&text::unpack_chat(body)));
                }
            }
            // From anyone in the world who is out of sight. Only worlds of rs-sdk send this.
            MESSAGE_WORLD => {
                let from = r.g8();
                let body = r.gdata(r.remaining());
                if !g.ignores.contains(&from) {
                    self.message(MessageKind::Public, text::screen_name_of(from), self.assets.words.filter(&text::unpack_chat(body)));
                }
            }
            CHAT_FILTER_SETTINGS => g.chat_modes = [r.g1() as u8, r.g1() as u8, r.g1() as u8],
            FRIENDLIST_LOADED => g.friend_status = r.g1() as u8,
            UPDATE_IGNORELIST => g.ignores = (0..r.len() / 8).map(|_| r.g8()).collect(),
            UPDATE_FRIENDLIST => {
                let (hash, world) = (r.g8(), r.g1() as u8);
                let name = text::screen_name_of(hash);
                let full = g.friends.len() >= 200;
                match g.friends.iter_mut().find(|f| f.hash == hash) {
                    Some(f) if f.world != world => {
                        f.world = world;
                        self.message(MessageKind::FriendStatus, String::new(), format!("{name} has logged {}.", if world > 0 { "in" } else { "out" }));
                    }
                    Some(_) => {}
                    None if !full => g.friends.push(Friend { hash, name, world }),
                    None => {}
                }
                self.game.friends.sort_by_key(|f| f.world == 0);
            }

            UPDATE_STAT => {
                let (stat, xp, level) = (r.g1() as u8, r.g4(), r.g1() as u8);
                if let Some(s) = g.stats.get_mut(stat as usize) {
                    let was = std::mem::replace(s, Stat { xp, level, base: level_for(xp, self.options.rs_sdk) }).level;
                    if stat == 3 && level == 0 {
                        (g.record.deaths, g.record.died) = (g.record.deaths + 1, Some(g.record.ticks));
                    } else if stat == 3 && was == 0 && g.record.deaths > g.record.respawns {
                        g.record.respawns += 1;
                    }
                    self.events.push_back(Event::Stat(stat));
                }
            }
            UPDATE_RUNENERGY => g.run_energy = r.g1() as u8,
            UPDATE_RUNWEIGHT => g.run_weight = r.g2b(),
            UPDATE_PID => {
                g.pid = r.g2() as u16;
                g.members = r.g1() == 1;
                g.me.index = g.pid;
            }
            VARP_SMALL => {
                let (varp, value) = (r.g2(), r.g1b());
                self.set_varp(varp, value);
            }
            VARP_LARGE => {
                let (varp, value) = (r.g2(), r.g4());
                self.set_varp(varp, value);
            }
            VARP_SYNC => {
                for i in 0..g.varps.len() {
                    if g.varps[i] != g.varps_server[i] {
                        g.varps[i] = g.varps_server[i];
                        g.loc_revision += 1;
                        self.events.push_back(Event::Varp(i as u16));
                    }
                }
            }
            SET_MULTIWAY => g.multi_combat = r.g1() == 1,
            MINIMAP_TOGGLE => g.minimap_state = r.g1() as u8,
            UPDATE_REBOOT_TIMER => g.reboot_at = Some(now + r.g2() as i64 * 30),
            UNSET_MAP_FLAG => {
                g.destination = None;
                let now = Some(g.record.ticks);
                g.record.stops = (g.record.stops.0 + 1, now);
                if !g.record.moved {
                    g.record.refusals = (g.record.refusals.0 + 1, now);
                }
            }
            LAST_LOGIN_INFO => {
                let welcome = Welcome {
                    last_address: r.g4() as u32,
                    days_since_login: r.g2() as u16,
                    days_since_recovery_change: r.g1() as u8,
                    unread_messages: r.g2() as u16,
                    members_elsewhere: r.g1() == 1,
                };
                g.welcome = Some(welcome);
                if welcome.last_address != 0 && g.ui.main.is_none() {
                    self.close_modal();
                    let recovery = welcome.days_since_recovery_change != 201 || welcome.members_elsewhere;
                    self.open_own(if recovery { 655 } else { 650 });
                }
            }
            SET_PLAYER_OP => {
                let (index, priority, op) = (r.g1(), r.g1(), r.gstr());
                if let Some(slot) = g.player_ops.get_mut((index - 1) as usize) {
                    *slot = (!op.eq_ignore_ascii_case("null")).then_some((op, priority == 0));
                }
            }
            HINT_ARROW => {
                let kind = r.g1();
                g.hint = match kind {
                    1 => Some(Hint::Npc(r.g2() as u16)),
                    10 => Some(Hint::Player(r.g2() as u16)),
                    2..=6 => {
                        let offset = [(64, 64), (0, 64), (128, 64), (64, 0), (64, 128)][kind as usize - 2];
                        Some(Hint::Tile { x: r.g2(), z: r.g2(), offset, height: r.g1() as u8 })
                    }
                    _ => None,
                };
                // Unused fields are padding.
                r.skip(r.remaining());
            }
            LOGOUT => self.end(),

            SYNTH_SOUND => self.events.push_back(Event::Sound { id: r.g2() as u16, loops: r.g1() as u8, delay: r.g2() as u16 }),
            MIDI_SONG => self.events.push_back(Event::Song(id(r))),
            MIDI_JINGLE => self.events.push_back(Event::Jingle { id: r.g2() as u16, delay: r.g2() as u16 }),

            REBUILD_NORMAL => {
                let zone = (r.g2(), r.g2());
                if g.centre_zone == zone && g.scene.is_some() {
                    return Ok(());
                }
                g.centre_zone = zone;
                g.base = Scene::base_of(zone);
                g.scene = None;
                g.awaiting_players = true;
                g.camera.cinematic = false;
                let (bx, bz) = g.base;
                let inside = |x: i32, z: i32| (bx..bx + 104).contains(&x) && (bz..bz + 104).contains(&z);
                g.ground_items.retain(|i| inside(i.x, i.z));
                g.loc_changes.retain(|c| inside(c.x, c.z));
                g.loc_revision += 1;
            }
            UPDATE_ZONE_PARTIAL_FOLLOWS => g.zone = (r.g1(), r.g1()),
            UPDATE_ZONE_FULL_FOLLOWS => {
                g.zone = (r.g1(), r.g1());
                let (x, z, level) = (g.base.0 + g.zone.0, g.base.1 + g.zone.1, g.level);
                let inside = |l: u8, tx: i32, tz: i32| l == level && (x..x + 8).contains(&tx) && (z..z + 8).contains(&tz);
                g.ground_items.retain(|i| !inside(i.level, i.x, i.z));
                g.revert_locs(&self.assets.config, |c| inside(c.level, c.x, c.z));
            }
            UPDATE_ZONE_PARTIAL_ENCLOSED => {
                g.zone = (r.g1(), r.g1());
                while r.remaining() > 0 {
                    let opcode = r.g1() as u8;
                    self.zone_packet(opcode, r)?;
                }
            }
            _ => return self.zone_packet(opcode, r),
        }
        Ok(())
    }

    fn open(&mut self, change: impl FnOnce(&mut Ui, &mut Reader), r: &mut Reader) {
        change(&mut self.game.ui, r);
        self.events.push_back(Event::Interfaces);
    }

    fn set_varp(&mut self, varp: i32, value: i32) {
        let g = &mut *self.game;
        let Some(server) = g.varps_server.get_mut(varp as usize) else { return };
        *server = value;
        if g.varps[varp as usize] != value {
            g.varps[varp as usize] = value;
            g.loc_revision += 1;
            self.events.push_back(Event::Varp(varp as u16));
        }
    }

    pub(crate) fn message(&mut self, kind: MessageKind, sender: String, text: String) {
        if kind == MessageKind::Game && self.game.ui.tutorial.is_some() {
            self.game.ui.tutorial_message = Some(text.as_str().into());
        }
        let message = Message { kind, sender, text };
        if self.options.history > 0 {
            let messages = &mut self.game.messages;
            if messages.len() >= self.options.history {
                messages.pop_front();
            }
            messages.push_back(message.clone());
        }
        self.events.push_back(Event::Message(message));
    }

    /// Requests from players arrive as text with a suffix.
    fn game_message(&mut self, message: String) {
        let request = |suffix| message.strip_suffix(suffix)?.split_once(':').or(message.split_once(':'));
        let (kind, name, text) = if let Some((name, _)) = request(":tradereq:") {
            (MessageKind::TradeRequest, name, "wishes to trade with you.")
        } else if let Some((name, _)) = request(":duelreq:") {
            (MessageKind::DuelRequest, name, "wishes to duel with you.")
        } else if let Some((name, text)) = request(":chalreq:") {
            (MessageKind::DuelRequest, name, text)
        } else {
            return self.message(MessageKind::Game, String::new(), message);
        };
        if !self.game.ignores.contains(&text::to_userhash(name)) {
            let (name, text) = (name.to_owned(), text.to_owned());
            self.message(kind, name, text);
        }
    }

    fn zone_packet(&mut self, opcode: u8, r: &mut Reader) -> Result {
        let g = &mut *self.game;
        let config = &self.assets.config;
        let now = self.now;
        let level = g.level;
        let pos = r.g1();
        let (lx, lz) = (g.zone.0 + (pos >> 4 & 7), g.zone.1 + (pos & 7));
        let (x, z) = (g.base.0 + lx, g.base.1 + lz);
        let inside = (0..104).contains(&lx) && (0..104).contains(&lz);
        let shape_angle = |info: i32| ((info >> 2) as u8, (info & 3) as u8);
        match opcode {
            LOC_ADD_CHANGE | LOC_DEL => {
                let (shape, angle) = shape_angle(r.g1());
                let loc = (opcode == LOC_ADD_CHANGE).then(|| (r.g2() as u16, shape, angle));
                if inside {
                    let change = LocChange { level, x, z, layer: Layer::of_shape(shape), loc, start: now, end: None, applied: false };
                    g.change_loc(change, now, config);
                }
            }
            LOC_ANIM => {
                let (shape, angle) = shape_angle(r.g1());
                let anim = r.g2() as u16;
                if self.options.animate && inside {
                    g.loc_motions.push(LocMotion { level, x, z, shape, angle, anim, start: now });
                }
                self.events.push_back(Event::LocAnim { x, z, shape, angle, anim });
            }
            OBJ_ADD | OBJ_REVEAL => {
                let (id, count) = (r.g2() as u16, r.g2());
                // The owner already saw the item when it was private.
                let own = opcode == OBJ_REVEAL && r.g2() as u16 == g.pid;
                if inside && !own {
                    g.ground_items.push(GroundItem { level, x, z, id, count });
                    g.sort_tile(level, x, z, config);
                }
            }
            OBJ_DEL => {
                let id = r.g2() as u16 & 0x7fff;
                if let Some(i) = g.ground_items.iter().position(|i| (i.level, i.x, i.z, i.id) == (level, x, z, id)) {
                    g.ground_items.remove(i);
                    g.sort_tile(level, x, z, config);
                }
            }
            OBJ_COUNT => {
                let (id, old, count) = (r.g2() as u16 & 0x7fff, r.g2(), r.g2());
                if let Some(i) = g.ground_items.iter_mut().find(|i| (i.level, i.x, i.z, i.id, i.count) == (level, x, z, id, old)) {
                    i.count = count;
                    g.sort_tile(level, x, z, config);
                }
            }
            MAP_PROJANIM => {
                let to = (x + r.g1b(), z + r.g1b());
                let target = r.g2b();
                let spotanim = r.g2() as u16;
                let (start_height, end_height) = (r.g1() * 4, r.g1() * 4);
                let (start, end) = (now + r.g2() as i64, now + r.g2() as i64);
                let (angle, start_distance) = (r.g1() as u8, r.g1() as u8);
                if inside && g.to_local(to.0, to.1).is_some() {
                    g.projectiles.push(Projectile { spotanim, level, from: (x, z), to, target, start_height, end_height, start, end, angle, start_distance });
                }
            }
            MAP_ANIM => {
                let (spotanim, height, start) = (r.g2() as u16, r.g1(), now + r.g2() as i64);
                if inside {
                    g.map_anims.push(MapAnim { spotanim, level, tile: (x, z), height, start });
                }
            }
            P_LOCMERGE => {
                let (shape, angle) = shape_angle(r.g1());
                let loc = r.g2() as u16;
                let (start, stop) = (now + r.g2() as i64, now + r.g2() as i64);
                let pid = r.g2() as u16;
                let (east, south, west, north) = (r.g1b(), r.g1b(), r.g1b(), r.g1b());
                let player = if pid == g.pid { Some(&mut g.me) } else { g.players.iter_mut().find(|p| p.index == pid).map(|p| &mut **p) };
                if let Some(player) = player {
                    let (min, max) = ((x + east.min(west), z + south.min(north)), (x + east.max(west), z + south.max(north)));
                    player.carried = Some(Box::new(Carried { loc, shape, angle, tile: (x, z), min, max, start, stop }));
                    let change = LocChange { level, x, z, layer: Layer::of_shape(shape), loc: None, start: start + 1, end: Some(stop + 1), applied: false };
                    g.change_loc(change, now, config);
                }
            }
            SOUND_AREA => {
                let (id, info) = (r.g2() as u16, r.g1());
                let (px, pz) = g.me.entity.tile();
                let radius = info >> 4 & 15;
                if (px - x).abs() <= radius && (pz - z).abs() <= radius {
                    self.events.push_back(Event::Sound { id, loops: (info & 7) as u8, delay: 0 });
                }
            }
            _ => return Err("unknown opcode"),
        }
        Ok(())
    }

    fn player_info(&mut self, r: &mut Reader) -> Result {
        let config = &self.assets.config;
        let g = &mut *self.game;
        // Who has more to read afterwards: `None` for ourselves, else a place in the new list.
        let mut updates: Vec<Option<usize>> = Vec::new();

        r.bits_start();
        if r.gbit(1) == 1 {
            let op = r.gbit(2);
            let extended = match op {
                0 => true,
                1 | 2 => {
                    for _ in 0..op {
                        g.me.entity.step(op == 2, r.gbit(3), config);
                    }
                    r.gbit(1) == 1
                }
                _ => {
                    g.level = r.gbit(2) as u8;
                    let tile = (g.base.0 + r.gbit(7), g.base.1 + r.gbit(7));
                    g.me.entity.teleport(r.gbit(1) == 1, tile, config);
                    r.gbit(1) == 1
                }
            };
            if extended {
                updates.push(None);
            }
        }

        let mut players = std::mem::take(&mut g.players);
        let mut gone = known(r, &mut players, |p| &mut p.entity, |i| updates.push(Some(i)), config).ok_or("too many players")?;
        let bits = r.len() * 8;
        while r.bitpos() + 10 < bits {
            let index = r.gbit(11) as u16;
            if index == 2047 {
                break;
            }
            let mut player = match gone.iter().position(|p| p.index == index) {
                Some(i) => gone.swap_remove(i),
                None => {
                    let mut player = Box::new(Player::new(index, self.options.animate));
                    if let Some(a) = g.appearances.get(&index) {
                        player.set_appearance(a.clone());
                    }
                    player
                }
            };
            let (x, z) = g.me.entity.tile();
            let tile = (x + offset(r), z + offset(r));
            player.entity.teleport(r.gbit(1) == 1, tile, config);
            if r.gbit(1) == 1 {
                updates.push(Some(players.len()));
            }
            players.push(player);
        }
        r.bits_end();
        g.players = players;

        for update in updates {
            self.player_extended(update, r)?;
        }
        if r.remaining() > 0 { Err("player info size mismatch") } else { Ok(()) }
    }

    fn player_extended(&mut self, which: Option<usize>, r: &mut Reader) -> Result {
        let mut mask = r.g1();
        if mask & 0x80 != 0 {
            mask += r.g1() << 8;
        }
        let g = &mut *self.game;
        let now = self.now;
        let config = &self.assets.config;
        let base = g.base;
        let player = match which {
            None => &mut g.me,
            Some(i) => &mut *g.players[i],
        };
        let mut chat = None;
        if mask & 0x1 != 0 {
            let len = r.g1() as usize;
            let data = r.gdata(len);
            let appearance = self.assets.share(data, || Appearance::decode(data, config)).ok_or("bad appearance")?;
            if which.is_some() {
                g.appearances.insert(player.index, appearance.clone());
            }
            player.set_appearance(appearance);
        }
        if mask & 0x2 != 0 {
            player.entity.animate(r, now, config);
        }
        if mask & 0x4 != 0 {
            player.entity.face_entity(r);
        }
        if mask & 0x8 != 0 {
            let said = r.gstr();
            let shown = said.strip_prefix('~');
            let text = shown.unwrap_or(&said).to_owned();
            if shown.is_some() || which.is_none() {
                chat = Some((MessageKind::Public, player.name().to_owned(), text.clone()));
            }
            player.entity.say(text, 0, 0, now + 150);
        }
        let (mut first, mut second) = (None, None);
        if mask & 0x10 != 0 {
            first = Some(player.entity.hit(r, now));
        }
        if mask & 0x20 != 0 {
            let square = (r.g2() as u16, r.g2() as u16);
            if let Some(m) = &mut player.entity.motion {
                m.face_square = square;
            }
        }
        // Both kinds of speech in one update are possible, so report the first before the second.
        if mask & 0x40 != 0 {
            let (colour, effect, staff) = (r.g1() as u8, r.g1() as u8, r.g1() as u8);
            let len = r.g1() as usize;
            let packed = r.gdata(len);
            let ignored = staff <= 1 && g.ignores.contains(&text::to_userhash(player.name()));
            if player.appearance.is_some() && !ignored {
                let text = self.assets.words.filter(&text::unpack_chat(packed));
                let kind = if (1..=3).contains(&staff) { MessageKind::StaffPublic(staff) } else { MessageKind::Public };
                player.entity.say(text.clone(), colour, effect, now + 150);
                let message = (kind, player.name().to_owned(), text);
                if let Some((kind, name, text)) = chat.replace(message) {
                    self.events.push_back(Event::Message(Message { kind, sender: name, text }));
                }
            }
        }
        if mask & 0x100 != 0 {
            player.entity.set_spotanim(r, now);
        }
        if mask & 0x200 != 0 {
            let mut tile = || ((base.0 + r.g1()) as u16, (base.1 + r.g1()) as u16);
            let (from, to) = (tile(), tile());
            let (reach_from, reach_to) = (now + r.g2() as i64, now + r.g2() as i64);
            let facing = r.g1() as u8;
            if let Some(m) = &mut player.entity.motion {
                m.exact = Some(Box::new(ExactMove { from, to, reach_from, reach_to, facing }));
                m.abort_route();
            }
        }
        if mask & 0x400 != 0 {
            second = Some(player.entity.hit(r, now));
        }
        if first.is_some() || second.is_some() {
            let me = Target::Player(g.pid);
            let who = which.and_then(|i| g.players.get(i)).map_or(0, |p| p.index);
            let (from, to) = match which {
                // Who faces the player is likely who it was.
                None => {
                    let npc = g.npcs.iter().find(|n| n.entity.facing == Some(me)).map(|n| Target::Npc(n.index));
                    (npc.or_else(|| g.players.iter().find(|p| p.entity.facing == Some(me)).map(|p| Target::Player(p.index))), None)
                }
                Some(_) => (None, Some(Target::Player(who))),
            };
            if which.is_none() || g.me.entity.facing == to {
                [first, second].into_iter().flatten().for_each(|b| g.record.blow(from, to, b));
            }
        }
        if let Some((kind, name, text)) = chat {
            self.message(kind, name, text);
        }
        Ok(())
    }

    fn npc_info(&mut self, r: &mut Reader) -> Result {
        let config = &self.assets.config;
        let now = self.now;
        let g = &mut *self.game;
        let mut updates: Vec<usize> = Vec::new();

        r.bits_start();
        let mut npcs = std::mem::take(&mut g.npcs);
        let mut gone = known(r, &mut npcs, |n| &mut n.entity, |i| updates.push(i), config).ok_or("too many npcs")?;
        let bits = r.len() * 8;
        while r.bitpos() + 21 < bits {
            let index = r.gbit(14) as u16;
            if index == 16383 {
                break;
            }
            let mut npc = match gone.iter().position(|n| n.index == index) {
                Some(i) => gone.swap_remove(i),
                None => Box::new(Npc::new(index, self.options.animate)),
            };
            if !npc.set_kind(r.gbit(11), config) {
                return Err("unknown npc type");
            }
            let (x, z) = g.me.entity.tile();
            let tile = (x + offset(r), z + offset(r));
            npc.entity.teleport(r.gbit(1) == 1, tile, config);
            if r.gbit(1) == 1 {
                updates.push(npcs.len());
            }
            npcs.push(npc);
        }
        r.bits_end();

        for i in updates {
            let npc = &mut npcs[i];
            let e = &mut npc.entity;
            let mask = r.g1();
            let mut hit = |e: &mut Entity, r: &mut Reader| {
                let (to, blow) = (Some(Target::Npc(npc.index)), e.hit(r, now));
                if g.me.entity.facing == to {
                    g.record.blow(None, to, blow);
                }
            };
            if mask & 0x1 != 0 {
                hit(e, r);
            }
            if mask & 0x2 != 0 {
                e.animate(r, now, config);
            }
            if mask & 0x4 != 0 {
                e.face_entity(r);
            }
            if mask & 0x8 != 0 {
                e.say(r.gstr(), 0, 0, now + 100);
            }
            if mask & 0x10 != 0 {
                hit(e, r);
            }
            if mask & 0x20 != 0 && !npc.set_kind(r.g2(), config) {
                return Err("unknown npc type");
            }
            let e = &mut npc.entity;
            if mask & 0x40 != 0 {
                e.set_spotanim(r, now);
            }
            if mask & 0x80 != 0 {
                let square = (r.g2() as u16, r.g2() as u16);
                if let Some(m) = &mut e.motion {
                    m.face_square = square;
                }
            }
        }
        g.npcs = npcs;
        if r.remaining() > 0 { Err("npc info size mismatch") } else { Ok(()) }
    }
}

/// Reads what those already in view did, and takes out who left. Passes on the places, after that, of
/// those that there is more to read about. `None` if the server counts more than there are.
fn known<T>(r: &mut Reader, list: &mut Vec<T>, entity: impl Fn(&mut T) -> &mut crate::Entity, mut extended: impl FnMut(usize), config: &lc_cache::config::Configs) -> Option<Vec<T>> {
    let count = r.gbit(8) as usize;
    if count > list.len() {
        return None;
    }
    let mut gone = list.split_off(count);
    let mut leaving = Vec::new();
    let mut i = 0;
    while i < count {
        // Most did nothing, which is a zero, so skip many at once.
        let idle = (r.peek_bits().leading_zeros() as usize).min(25).min(count - i);
        if idle > 0 {
            r.gbit(idle);
            i += idle;
            continue;
        }
        r.gbit(1);
        let op = r.gbit(2);
        if op == 3 {
            leaving.push(i);
        } else {
            for _ in 0..op {
                entity(&mut list[i]).step(op == 2, r.gbit(3), config);
            }
            if op == 0 || r.gbit(1) == 1 {
                extended(i - leaving.len());
            }
        }
        i += 1;
    }
    if !leaving.is_empty() {
        let mut next = leaving.iter().peekable();
        let mut i = 0;
        gone.extend(list.extract_if(.., |_| {
            let leaves = next.next_if_eq(&&i).is_some();
            i += 1;
            leaves
        }));
    }
    Some(gone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Entity;

    #[test]
    fn those_in_view_are_read_together() {
        let mut state = 3u32;
        let mut below = |n: u32| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) % n
        };
        for round in 0..200 {
            let there = below(256) as usize;
            let count = there - below(1 + there.min(5) as u32) as usize;
            let mut bits = String::new();
            let mut put = |value: usize, n: usize| bits.push_str(&format!("{value:0n$b}"));
            put(count, 8);
            // Who stays with how many steps, who leaves, and who there is more about.
            let (mut stay, mut leave, mut more) = (Vec::new(), (count..there).collect::<Vec<_>>(), Vec::new());
            for i in 0..count {
                let does = if below(1 + round % 40) == 0 { below(4) as usize } else { 4 };
                put((does != 4) as usize, 1);
                if does != 4 {
                    put(does, 2);
                }
                if does == 3 {
                    leave.push(i);
                    continue;
                }
                let steps = if does == 4 { 0 } else { does };
                (0..steps).for_each(|_| put(1, 3));
                let extended = does == 0 || steps > 0 && below(2) == 1;
                if steps > 0 {
                    put(extended as usize, 1);
                }
                if extended {
                    more.push(stay.len());
                }
                stay.push((i, steps as i32));
            }
            put(0x155, 9);
            let used = bits.len();
            bits.push_str(&"0".repeat(used.next_multiple_of(8) - used));
            let data: Vec<u8> = bits.as_bytes().chunks(8).map(|b| b.iter().fold(0, |v, b| v << 1 | (b & 1))).collect();

            let mut list: Vec<(usize, Entity)> = (0..there).map(|i| (i, Entity::default())).collect();
            let (mut r, mut extended) = (Reader::new(&data), Vec::new());
            r.bits_start();
            let gone = known(&mut r, &mut list, |e| &mut e.1, |i| extended.push(i), &Default::default()).unwrap();
            assert_eq!(gone.iter().map(|g| g.0).collect::<Vec<_>>(), leave, "round {round}");
            assert_eq!(list.iter().map(|(i, e)| (*i, e.tile().1)).collect::<Vec<_>>(), stay);
            assert_eq!((extended, r.gbit(9)), (more, 0x155));
        }
        let mut r = Reader::new(&[2, 0]);
        r.bits_start();
        assert!(known(&mut r, &mut vec![Entity::default()], |e| e, drop, &Default::default()).is_none());
    }
}
