use crate::{
    Art, Local,
    camera::Drift,
    debug::{Debug, Request},
    icons::Models,
    interface::{self, Painter},
    local::{Area, Cross, Slot},
    menu::{self, Choice},
    overlays,
    panels::{self, CHAT_HEIGHT},
    stage::{Stage, Tools},
};
use lc_client::{Game, Session};
use lc_render::{Canvas, RenderAssets};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

pub const WIDTH: usize = 765;
pub const HEIGHT: usize = 503;

/// The canvases that make up the screen, each with its place.
struct Panes {
    game: Canvas,
    map: Canvas,
    side: Canvas,
    chat: Canvas,
    top_tabs: Canvas,
    bottom_tabs: Canvas,
    modes: Canvas,
}

pub(crate) const GAME: (i32, i32) = (4, 4);
pub(crate) const MAP: (i32, i32) = (550, 4);
pub(crate) const SIDE: (i32, i32) = (553, 205);
pub(crate) const CHAT: (i32, i32) = (17, 357);
const TOP_TABS: (i32, i32) = (516, 160);
const BOTTOM_TABS: (i32, i32) = (496, 466);
const MODES: (i32, i32) = (0, 453);

/// Shows one session at a time on a screen of [`WIDTH`] by [`HEIGHT`] pixels.
pub struct View {
    pub(crate) art: Arc<Art>,
    models: Models,
    pub(crate) stage: Stage,
    pub(crate) local: Local,
    panes: Panes,
    screen: Vec<u32>,
    /// Cycle of the last frame.
    drawn: i64,
    pub(crate) chat_scroll: i32,
    pub(crate) chat_height: i32,
    /// Numbers from 0 up to 1, for camera shake and where animated locs start.
    random: Box<dyn FnMut() -> f64 + Send>,
    /// What a click can do, as of the last frame, and the inventory slot under the mouse.
    pub(crate) choices: Vec<Choice>,
    pub(crate) hovered: Option<Slot>,
    /// Whether the left button, the grip of a scrollbar and the control key are held.
    pub(crate) held: bool,
    pub(crate) grip: bool,
    pub(crate) control: bool,
    /// Where to walk to, on the canvas of the scene.
    pub(crate) walk: Option<(i32, i32)>,
    /// Interfaces that were open in the last frame, whose animations go on.
    open: Vec<u16>,
    /// What the panels and the map were last painted from.
    panels: Option<Panels>,
    mapped: Option<Mapped>,
    /// Whether the mouse or keyboard did something since the last frame.
    pub(crate) touched: bool,
    /// Whether the last frame differs from the one before it.
    changed: bool,
    pub(crate) debug: Debug,
}

/// What everything around the scene depends on, besides input and things that move by themselves.
/// Flashing also serves as a limit on how long anything can be out of date.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Panels {
    revision: u64,
    models: u32,
    flash: bool,
    over: [Option<u16>; 3],
}

/// What the map depends on besides [`Panels`].
#[derive(PartialEq, Eq)]
struct Mapped {
    panels: Panels,
    yaw: i32,
    drift: (i32, i32),
    places: u64,
}

/// Stands for where everyone on the map is.
fn places(game: &Game) -> u64 {
    let mut hasher = DefaultHasher::new();
    let others = game.players.iter().map(|p| &p.entity).chain(game.npcs.iter().map(|n| &n.entity));
    for entity in others.chain([&game.me.entity]) {
        entity.motion().fine.hash(&mut hasher);
    }
    hasher.finish()
}

/// Returns whether that changed anything.
pub(crate) fn copy(screen: &mut [u32], from: &Canvas, (x, y): (i32, i32)) -> bool {
    let mut changed = false;
    let (x, w) = (x as usize, (from.width() as usize).min(WIDTH - x as usize));
    let rows = screen.as_chunks_mut::<WIDTH>().0.iter_mut().skip(y as usize);
    for (to, from) in rows.zip(from.pixels().chunks_exact(from.width() as usize)) {
        let (to, from) = (&mut to[x..x + w], &from[..w]);
        if to != from {
            to.copy_from_slice(from);
            changed = true;
        }
    }
    changed
}

/// Numbers from 0 up to 1, good enough to look random.
pub fn noise() -> impl FnMut() -> f64 + Send + 'static {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 32) as f64 / (1u64 << 32) as f64
    }
}

/// What painting any pane takes.
struct Brush<'a> {
    art: &'a Art,
    local: &'a Local,
    session: &'a Session,
    elapsed: i32,
}

impl Brush<'_> {
    /// Returns a layer to scroll, and by how much.
    fn paint<'a>(&'a mut self, canvas: &'a mut Canvas, area: Area, models: &'a mut Models, draw: impl FnOnce(&mut Painter<'a>)) -> Option<(u16, i32)> {
        canvas.reset_clip();
        let mut painter = Painter {
            canvas,
            art: self.art,
            models,
            assets: self.session.assets(),
            game: self.session.game(),
            local: self.local,
            area,
            cycle: self.session.cycle(),
            elapsed: self.elapsed,
            nudge: None,
        };
        draw(&mut painter);
        painter.nudge
    }
}

impl View {
    /// Replaces the source of random numbers, to get the same picture every time.
    pub fn set_random(&mut self, random: impl FnMut() -> f64 + Send + 'static) {
        self.random = Box::new(random);
    }

    /// Keeps the camera and the map at a fixed distance from where they belong, instead of letting them drift: 128ths
    /// of a tile east and north, yaw, and then the angle of the map and its size, in 256ths.
    pub fn hold_still(&mut self, drift: [i32; 5]) {
        self.stage.camera.hold(Drift::hold(drift));
    }

    /// Frames to draw per second at most, as chosen with `::fps`.
    pub fn rate(&self) -> u32 {
        self.debug.rate
    }

    /// Whether to show the frame rate, and the memory along with it if [`View::set_memory`] tells.
    pub fn shows_rate(&self) -> bool {
        self.debug.shown
    }

    /// How much memory the process takes, in KiB.
    pub fn set_memory(&mut self, kib: i64) {
        self.debug.memory = Some(kib);
    }

    /// What a debug command asked for that is not for the view to do.
    pub fn take_request(&mut self) -> Option<Request> {
        self.debug.request.take()
    }

    pub fn new(art: Arc<Art>, assets: Arc<RenderAssets>) -> Self {
        let like = |s: &lc_render::IndexedSprite| Canvas::new(s.frame.full_width, s.frame.full_height);
        let panes = Panes {
            game: Canvas::new(512, 334),
            map: Canvas::new(172, 156),
            side: Canvas::new(190, 261),
            chat: Canvas::new(479, 96),
            top_tabs: like(&art.top_tabs),
            bottom_tabs: like(&art.bottom_tabs),
            modes: like(&art.modes_back),
        };
        let mut screen = vec![0; WIDTH * HEIGHT];
        for (sprite, x, y) in &art.border {
            let mut canvas = Canvas::new(sprite.frame.width, sprite.frame.height);
            sprite.draw_opaque(&mut canvas, -sprite.frame.offset_x, -sprite.frame.offset_y);
            copy(&mut screen, &canvas, (*x, *y));
        }
        View {
            models: Models::new(assets, art.palette(2).clone()),
            local: Local::default(),
            panes,
            screen,
            drawn: 0,
            chat_scroll: 0,
            chat_height: CHAT_HEIGHT + 1,
            stage: Stage::default(),
            random: Box::new(noise()),
            choices: Vec::new(),
            hovered: None,
            held: false,
            grip: false,
            control: false,
            walk: None,
            open: Vec::new(),
            panels: None,
            mapped: None,
            touched: false,
            changed: true,
            debug: Debug::default(),
            art,
        }
    }

    /// The screen as it was last drawn, row by row, as 0xRRGGBB.
    pub fn screen(&self) -> &[u32] {
        &self.screen
    }

    /// Draws a session as it is now.
    pub fn draw(&mut self, session: &mut Session) -> &[u32] {
        let assets = session.assets().clone();
        let cycle = session.cycle();
        self.debug.count();
        let elapsed = (cycle - self.drawn).clamp(0, 500) as i32;
        self.drawn = cycle;
        self.models.set_palette(self.art.palette(panels::setting(session.game(), &assets, 1)));
        // Counted before painting: a model that arrives meanwhile may have been left out.
        let models = self.models.assets.added();
        // What just ended shows for the last time in the frame before.
        let busy = self.is_busy();
        session.hurry = self.control;
        self.animate(session, elapsed);
        self.pass(session, elapsed);

        let mut nudges = Vec::new();
        let walk = self.walk.take();
        let ready = self.draw_scene(session, elapsed, walk);
        if let (Some((x, y)), Some((tx, tz))) = (walk, self.stage.clicked) {
            let (bx, bz) = session.game().base;
            if session.walk_to(bx + tx as i32, bz + tz as i32, self.control) {
                self.local.cross = Some(Cross { at: (x + GAME.0, y + GAME.1), used: false, start: cycle });
            }
        }
        {
            let (canvas, mut on) = (&mut self.panes.game, Self::brush(&self.art, &self.local, session, elapsed));
            if ready {
                nudges.extend(on.paint(canvas, Area::Game, &mut self.models, |p| {
                    overlays::entities(p, &self.stage);
                    overlays::private_messages(p);
                    overlays::cross(p, &self.local);
                    for root in [p.game.ui.overlay, p.game.ui.main].into_iter().flatten() {
                        p.root(root);
                    }
                }));
            } else {
                let font = &self.art.fonts[1];
                font.draw_centred(canvas, "Loading - please wait.", 257, 151, 0);
                font.draw_centred(canvas, "Loading - please wait.", 256, 150, 0xffffff);
            }
        }

        let mut bars = Vec::new();
        if self.local.menu.is_none() && self.local.drag.is_none() {
            let picked = if ready { self.models.renderer.picked() } else { &[] };
            let hover = menu::find(session, &self.art, &self.local, picked, self.chat_scroll);
            (self.choices, self.local.over, self.hovered, bars) = (hover.choices, hover.over, hover.slot, hover.bars);
        }
        self.scroll(session, &bars, elapsed);
        let (revision, now_busy) = (session.revision(), self.is_busy());

        let (art, debug) = (&*self.art, &self.debug);
        let mut on = Self::brush(art, &self.local, session, elapsed);
        let menu_in = |area: Area| self.local.menu.as_ref().filter(|m| m.area == area);
        if ready {
            on.paint(&mut self.panes.game, Area::Game, &mut self.models, |p| {
                match (menu_in(Area::Game), &self.local.menu) {
                    (Some(menu), _) => menu.draw(p.canvas, art, self.local.mouse),
                    (None, None) => menu::feedback(p.canvas, art, &self.choices, &self.local.aim, cycle),
                    (None, Some(_)) => {}
                }
                overlays::status(p);
                debug.draw(p);
            });
        }
        let panels = Panels { revision, models, flash: panels::blink(cycle), over: self.local.over };
        let stale = std::mem::take(&mut self.touched) || busy || now_busy || self.panels != Some(panels);
        self.panels = Some(panels);
        if stale {
            nudges.extend(on.paint(&mut self.panes.side, Area::Side, &mut self.models, |p| {
                let ui = &p.game.ui;
                art.side_back.draw(p.canvas, 0, 0);
                if let Some(root) = ui.side.or(ui.tabs.get(ui.active_tab as usize).copied().flatten()) {
                    p.root(root);
                }
                if let Some(menu) = menu_in(Area::Side) {
                    menu.draw(p.canvas, art, self.local.mouse);
                }
            }));
            let (scroll, height) = (self.chat_scroll, &mut self.chat_height);
            nudges.extend(on.paint(&mut self.panes.chat, Area::Chat, &mut self.models, |p| {
                let new = panels::chat(p, scroll);
                if new > 0 {
                    *height = new;
                }
                if let Some(menu) = menu_in(Area::Chat) {
                    menu.draw(p.canvas, art, self.local.mouse);
                }
            }));
        }
        let game = session.game();
        let drift = self.stage.camera.drift.unwrap_or_default().map();
        let mapped = Some(Mapped { panels: Panels { over: [None; 3], ..panels }, yaw: self.stage.camera.yaw, drift, places: places(game) });
        let moved = self.mapped != mapped;
        if moved {
            self.mapped = mapped;
            panels::minimap(&mut self.panes.map, art, game, &assets.config, cycle, self.stage.camera.yaw, drift, &self.stage.map, &self.stage.symbols);
        }
        if stale {
            panels::tabs(&mut self.panes.top_tabs, art, game, cycle, false);
            panels::tabs(&mut self.panes.bottom_tabs, art, game, cycle, true);
            panels::chat_modes(&mut self.panes.modes, art, game);
        }

        let p = &self.panes;
        self.changed = false;
        for (painted, canvas, at) in [
            (true, &p.game, GAME),
            (moved, &p.map, MAP),
            (stale, &p.side, SIDE),
            (stale, &p.chat, CHAT),
            (stale, &p.top_tabs, TOP_TABS),
            (stale, &p.bottom_tabs, BOTTOM_TABS),
            (stale, &p.modes, MODES),
        ] {
            self.changed |= painted && copy(&mut self.screen, canvas, at);
        }
        for (layer, by) in nudges {
            self.scroll_layer(session, layer, by);
        }
        &self.screen
    }

    /// Writes a message over the scene, for when there is no session to draw.
    pub fn notice(&mut self, lines: &[&str]) -> &[u32] {
        let canvas = &mut self.panes.game;
        canvas.reset_clip();
        for (y, line) in (143..).step_by(15).zip(lines) {
            self.art.fonts[1].draw_centred(canvas, line, 257, y + 1, 0);
            self.art.fonts[1].draw_centred(canvas, line, 256, y, 0xffffff);
        }
        self.changed = copy(&mut self.screen, canvas, GAME);
        &self.screen
    }

    /// Draws the last frame again, and all of it. That should never make a difference.
    pub fn redraw(&mut self, session: &mut Session) -> &[u32] {
        (self.panels, self.mapped) = (None, None);
        // Water has moved on since.
        let ahead = self.models.renderer.pen.scrolls();
        if let Some(then) = self.models.renderer.forget() {
            self.models.renderer.pen.set_scrolls(then);
        }
        self.draw(session);
        self.models.renderer.pen.set_scrolls(ahead);
        &self.screen
    }

    /// Whether the screen looks different from the one before it.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Whether anything in the panels moves by itself.
    fn is_busy(&self) -> bool {
        let l = &self.local;
        self.held || l.menu.is_some() || l.drag.is_some() || l.pressed.is_some() || !l.frames.is_empty()
    }

    /// Lets time pass for what only this view knows about.
    fn pass(&mut self, session: &Session, elapsed: i32) {
        let local = &mut self.local;
        if let Some(drag) = &mut local.drag {
            drag.cycles += elapsed;
        }
        if let Some(pressed) = &mut local.pressed {
            pressed.1 -= elapsed;
        }
        local.pressed = local.pressed.filter(|p| p.1 > 0);
        local.menu = local.menu.take().filter(|m| !m.is_left(local.mouse));
        local.design.get_or_insert_with(|| session.default_design(false));
        if session.game().ui.count_dialog {
            // Asking for a number takes the place of any other question.
            local.prompt = None;
        } else {
            local.count.clear();
        }
    }

    fn draw_scene(&mut self, session: &Session, elapsed: i32, click: Option<(i32, i32)>) -> bool {
        let mouse = (self.local.mouse.0 - GAME.0, self.local.mouse.1 - GAME.1);
        let mouse = Some(mouse).filter(|m| (0..512).contains(&m.0) && (0..334).contains(&m.1));
        let mut tools = Tools {
            art: &self.art,
            mouse,
            click,
            renderer: &mut self.models.renderer,
            palette: &self.models.palette,
            models: &self.models.assets,
            random: &mut *self.random,
        };
        self.stage.draw(&mut self.panes.game, session, &mut tools, elapsed)
    }

    fn brush<'a>(art: &'a Art, local: &'a Local, session: &'a Session, elapsed: i32) -> Brush<'a> {
        Brush { art, local, session, elapsed }
    }

    /// Draws any interface as if it were open in the game area.
    pub fn interface(&mut self, session: &Session, id: u16) -> Canvas {
        let mut canvas = Canvas::new(512, 334);
        let mut painter = Painter {
            canvas: &mut canvas,
            art: &self.art,
            models: &mut self.models,
            assets: session.assets(),
            game: session.game(),
            local: &self.local,
            area: Area::Game,
            cycle: session.cycle(),
            elapsed: 0,
            nudge: None,
        };
        painter.root(id);
        canvas
    }

    /// Moves a layer under a dragged item, and the place where it was picked up along with it.
    fn scroll_layer(&mut self, session: &mut Session, layer: u16, by: i32) {
        let assets = session.assets().clone();
        if let Some(part) = interface::Part::new(&assets, session.game(), layer) {
            let position = part.scroll(session.game()).1 + by;
            session.scroll(layer, position);
        }
        if let Some(drag) = &mut self.local.drag {
            drag.grab.1 -= by;
        }
    }

    /// Moves on animations in interfaces. They start over when an interface opens.
    fn animate(&mut self, session: &Session, elapsed: i32) {
        let ui = &session.game().ui;
        let open: Vec<u16> = [ui.main, ui.side, ui.chat, ui.overlay].into_iter().flatten().collect();
        let interfaces = &session.assets().interfaces;
        self.local.frames.retain(|&id, _| {
            interfaces.get(id).is_some_and(|c| open.contains(&c.layer) && self.open.contains(&c.layer))
        });
        for &root in &open {
            let elapsed = if self.open.contains(&root) { elapsed } else { 0 };
            interface::animate(session.assets(), session.game(), &mut self.local.frames, root, elapsed);
        }
        self.open = open;
    }
}
