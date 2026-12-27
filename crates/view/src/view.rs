use crate::{
    Art, Local,
    icons::Models,
    interface::{self, Painter},
    local::Area,
    overlays,
    panels::{self, CHAT_HEIGHT, MapView},
    stage::{Stage, Tools},
};
use lc_client::Session;
use lc_render::{Canvas, RenderAssets, Sprite};
use std::sync::Arc;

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
    art: Arc<Art>,
    models: Models,
    stage: Stage,
    local: Local,
    panes: Panes,
    screen: Vec<u32>,
    /// Cycle of the last frame.
    drawn: i64,
    chat_scroll: i32,
    chat_height: i32,
    /// Numbers from 0 up to 1, for camera shake and where animated locs start.
    random: Box<dyn FnMut() -> f64 + Send>,
    map_image: Sprite,
    /// Interfaces that were open in the last frame, whose animations go on.
    open: Vec<u16>,
}

fn copy(screen: &mut [u32], from: &Canvas, (x, y): (i32, i32)) {
    let (x, w) = (x as usize, (from.width() as usize).min(WIDTH - x as usize));
    let rows = screen.as_chunks_mut::<WIDTH>().0.iter_mut().skip(y as usize);
    for (to, from) in rows.zip(from.pixels().chunks_exact(from.width() as usize)) {
        to[x..x + w].copy_from_slice(&from[..w]);
    }
}

/// Good enough to look random.
fn noise() -> impl FnMut() -> f64 {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 32) as f64 / (1u64 << 32) as f64
    }
}

impl View {
    /// Replaces the source of random numbers, to get the same picture every time.
    pub fn set_random(&mut self, random: impl FnMut() -> f64 + Send + 'static) {
        self.random = Box::new(random);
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
            map_image: Sprite::default(),
            open: Vec::new(),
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
        let elapsed = (cycle - self.drawn).clamp(0, 500) as i32;
        self.drawn = cycle;
        self.models.set_palette(self.art.palette(panels::setting(session.game(), &assets, 1)));
        self.animate(session, elapsed);

        let game = session.game();
        let ui = &game.ui;
        let palette = self.models.palette.clone();
        let render = self.models.assets.clone();
        let mut tools = Tools { renderer: &mut self.models.renderer, palette: &palette, models: &render, random: &mut *self.random };
        let ready = self.stage.draw(&mut self.panes.game, session, &mut tools, elapsed);
        let stage = &self.stage;
        let mut nudges = Vec::new();
        let (art, local, models) = (&*self.art, &self.local, &mut self.models);
        let mut paint = |canvas: &mut Canvas, area: Area, draw: &mut dyn FnMut(&mut Painter)| {
            canvas.reset_clip();
            let mut painter = Painter { canvas, art, models, assets: &assets, game, local, area, cycle, elapsed, nudge: None };
            draw(&mut painter);
            nudges.extend(painter.nudge);
        };

        paint(&mut self.panes.game, Area::Game, &mut |p| {
            if !ready {
                let font = &art.fonts[1];
                font.draw_centred(p.canvas, "Loading - please wait.", 257, 151, 0);
                font.draw_centred(p.canvas, "Loading - please wait.", 256, 150, 0xffffff);
                return;
            }
            overlays::entities(p, stage);
            overlays::private_messages(p);
            overlays::cross(p, local);
            for root in [ui.overlay, ui.main].into_iter().flatten() {
                p.root(root);
            }
            overlays::status(p);
        });
        paint(&mut self.panes.side, Area::Side, &mut |p| {
            art.side_back.draw(p.canvas, 0, 0);
            if let Some(root) = ui.side.or(ui.tabs.get(ui.active_tab as usize).copied().flatten()) {
                p.root(root);
            }
        });
        let (scroll, height) = (self.chat_scroll, &mut self.chat_height);
        paint(&mut self.panes.chat, Area::Chat, &mut |p| {
            let new = panels::chat(p, scroll);
            if new > 0 {
                *height = new;
            }
        });
        panels::minimap(&mut self.panes.map, art, game, &assets.config, cycle, MapView { yaw: self.stage.camera.yaw }, &self.map_image, &[]);
        panels::tabs(&mut self.panes.top_tabs, art, game, cycle, false);
        panels::tabs(&mut self.panes.bottom_tabs, art, game, cycle, true);
        panels::chat_modes(&mut self.panes.modes, art, game);

        let p = &self.panes;
        for (canvas, at) in [
            (&p.game, GAME),
            (&p.map, MAP),
            (&p.side, SIDE),
            (&p.chat, CHAT),
            (&p.top_tabs, TOP_TABS),
            (&p.bottom_tabs, BOTTOM_TABS),
            (&p.modes, MODES),
        ] {
            copy(&mut self.screen, canvas, at);
        }
        for (layer, by) in nudges {
            self.scroll_layer(session, layer, by);
        }
        &self.screen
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
