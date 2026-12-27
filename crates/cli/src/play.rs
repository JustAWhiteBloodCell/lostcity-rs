//! A window to play in. It shows one session at a time, while the others carry on without the cost of
//! drawing.

use crate::{Result, account, art};
use lc_cache::{Archive, Assets, unpack_file};
use lc_client::{CYCLE_MS, Session};
use lc_net::{Driver, Files, Link, OnDemand, SessionId, World};
use lc_render::RenderAssets;
use lc_view::{Art, Button, HEIGHT, Key, View, WIDTH};
use softbuffer::{Context, Surface};
use std::{
    collections::HashSet,
    num::NonZeroU32,
    rc::Rc,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, KeyEvent, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key as Pressed, NamedKey},
    window::{Window, WindowId},
};

const FRAME: Duration = Duration::from_millis(CYCLE_MS);
const F_KEYS: [NamedKey; 12] = [
    NamedKey::F1,
    NamedKey::F2,
    NamedKey::F3,
    NamedKey::F4,
    NamedKey::F5,
    NamedKey::F6,
    NamedKey::F7,
    NamedKey::F8,
    NamedKey::F9,
    NamedKey::F10,
    NamedKey::F11,
    NamedKey::F12,
];

/// Gets the models that drawing asks for, until the window closes.
fn load_models(assets: &Assets, mut service: OnDemand, models: &RenderAssets, wanted: &Receiver<Vec<u16>>) {
    while let Ok(mut batch) = wanted.recv() {
        batch.extend(wanted.try_iter().flatten());
        let files: Vec<_> = batch.into_iter().map(|id| (Archive::Model, id)).collect();
        while let Err(e) = service.fetch(&assets.index, &files, |_, id, data| models.add_model(id, data.and_then(|d| unpack_file(&d)).as_deref())) {
            eprintln!("models: {e}");
            thread::sleep(Duration::from_secs(1));
        }
    }
}

/// How the screen fits in the window: as large as possible, in the middle.
#[derive(Clone, Copy)]
struct Fit {
    size: (usize, usize),
    left: usize,
    top: usize,
    width: usize,
    height: usize,
}

impl Fit {
    fn new(w: usize, h: usize) -> Self {
        let (width, height) = if w * HEIGHT <= h * WIDTH { (w, w * HEIGHT / WIDTH) } else { (h * WIDTH / HEIGHT, h) };
        let (width, height) = (width.max(1), height.max(1));
        Fit { size: (w, h), left: w.saturating_sub(width) / 2, top: h.saturating_sub(height) / 2, width, height }
    }

    /// The point of the screen under a point of the window.
    fn point(&self, x: f64, y: f64) -> (i32, i32) {
        let scale = |v: f64, start: usize, size: usize, full: usize| ((v - start as f64) * full as f64 / size as f64).floor() as i32;
        (scale(x, self.left, self.width, WIDTH), scale(y, self.top, self.height, HEIGHT))
    }

    fn draw(&self, screen: &[u32], window: &mut [u32]) {
        let (w, h) = self.size;
        if (w, h) == (WIDTH, HEIGHT) {
            window.copy_from_slice(screen);
            return;
        }
        window[..self.top * w].fill(0);
        window[(self.top + self.height).min(h) * w..].fill(0);
        let mut last = None;
        for y in 0..self.height.min(h) {
            let (row, from) = ((self.top + y) * w, y * HEIGHT / self.height);
            if last == Some(from) {
                window.copy_within(row - w..row, row);
                continue;
            }
            last = Some(from);
            let (from, to) = (&screen[from * WIDTH..][..WIDTH], &mut window[row..row + w]);
            to.fill(0);
            for (x, to) in to[self.left..].iter_mut().take(self.width).enumerate() {
                *to = from[x * WIDTH / self.width];
            }
        }
    }
}

struct Player {
    name: String,
    id: SessionId,
    /// Made when it is first shown.
    view: Option<View>,
}

struct Screen {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    fit: Fit,
}

struct App {
    driver: Driver,
    players: Vec<Player>,
    shown: usize,
    art: Arc<Art>,
    models: Arc<RenderAssets>,
    wanted: Sender<Vec<u16>>,
    /// Models on their way.
    asked: HashSet<u16>,
    screen: Option<Screen>,
    hidden: bool,
    /// Whether the mouse moved since the last frame, which decides what a click does.
    moved: bool,
    /// Whether we asked for a redraw. If not, the window lost what it showed.
    due: bool,
    lost: bool,
    presented: Instant,
    next: Instant,
    result: Result,
}

impl App {
    fn show(&mut self, index: usize) {
        let Some(player) = self.players.get(index) else { return };
        self.driver.animate(self.players[self.shown].id, false);
        self.driver.animate(player.id, true);
        self.release();
        self.shown = index;
        self.lost = true;
    }

    /// Lets go of every key and button, for when we would not hear of it.
    fn release(&mut self) {
        self.with(|view, session| {
            for key in [Key::Left, Key::Right, Key::Up, Key::Down, Key::Control] {
                view.key(key, false);
            }
            view.mouse_up(session);
        });
    }

    fn with(&mut self, act: impl FnOnce(&mut View, &mut Session)) {
        let player = &mut self.players[self.shown];
        if let Some(session) = self.driver.session_mut(player.id).filter(|s| s.is_in_game()) {
            act(player.view.get_or_insert_with(|| View::new(self.art.clone(), self.models.clone())), session);
        }
    }

    fn title(&self) -> String {
        let player = &self.players[self.shown];
        match self.players.len() {
            1 => format!("{} - Lost City", player.name),
            n => format!("{} (F{} of {n}) - Lost City", player.name, self.shown + 1),
        }
    }

    fn draw(&mut self) -> Result {
        self.moved = false;
        let title = self.title();
        let Some(screen) = &mut self.screen else { return Ok(()) };
        if screen.window.title() != title {
            screen.window.set_title(&title);
        }
        let player = &mut self.players[self.shown];
        let view = player.view.get_or_insert_with(|| View::new(self.art.clone(), self.models.clone()));
        let ready = self.driver.session(player.id).is_some_and(Session::is_in_game);
        let known = self.driver.session(player.id).is_some_and(|s| s.game().me.appearance.is_some());
        match self.driver.link(player.id) {
            Some(Link::Closed(why)) => view.notice(&[why]),
            _ if known && !ready => view.notice(&["Connection lost", "Please wait - attempting to reestablish"]),
            _ if !ready => view.notice(&["Connecting to server..."]),
            _ => match self.driver.session_mut(player.id) {
                Some(session) => view.draw(session),
                None => return Ok(()),
            },
        };
        let (w, h) = screen.fit.size;
        // A request of the system to redraw can hide behind one of ours, so never wait for long.
        let show = view.changed() || self.lost || self.presented.elapsed() > Duration::from_secs(1);
        if show && let (Some(w), Some(h)) = (NonZeroU32::new(w as u32), NonZeroU32::new(h as u32)) {
            (self.lost, self.presented) = (false, Instant::now());
            screen.surface.resize(w, h).map_err(|e| e.to_string())?;
            let mut buffer = screen.surface.buffer_mut().map_err(|e| e.to_string())?;
            screen.fit.draw(view.screen(), &mut buffer);
            screen.window.pre_present_notify();
            buffer.present().map_err(|e| e.to_string())?;
        }

        self.asked.retain(|&id| !self.models.has_model(id));
        let new: Vec<_> = self.models.take_wanted().into_iter().filter(|&id| self.asked.insert(id)).collect();
        if !new.is_empty() {
            self.wanted.send(new)?;
        }
        Ok(())
    }

    /// Lets the sessions run. Says whether any of them has a future.
    fn turn(&mut self, wait: Duration) -> Result<bool> {
        for id in self.driver.turn(wait)? {
            if let Some(session) = self.driver.session_mut(id) {
                while session.next_event().is_some() {}
            }
        }
        Ok(self.players.iter().any(|p| !matches!(self.driver.link(p.id), Some(Link::Closed(_)))))
    }

    fn key(&mut self, event: &KeyEvent) {
        let down = event.state == ElementState::Pressed;
        let held = match event.logical_key {
            Pressed::Named(NamedKey::ArrowLeft) => Some(Key::Left),
            Pressed::Named(NamedKey::ArrowRight) => Some(Key::Right),
            Pressed::Named(NamedKey::ArrowUp) => Some(Key::Up),
            Pressed::Named(NamedKey::ArrowDown) => Some(Key::Down),
            Pressed::Named(NamedKey::Control) => Some(Key::Control),
            _ => None,
        };
        if let Some(key) = held {
            self.with(|view, _| view.key(key, down));
            return;
        }
        if !down {
            return;
        }
        if let Pressed::Named(name) = &event.logical_key
            && let Some(index) = F_KEYS.iter().position(|k| k == name)
        {
            self.show(index);
            return;
        }
        let text = match &event.logical_key {
            Pressed::Named(NamedKey::Enter) => "\n",
            Pressed::Named(NamedKey::Backspace) => "\u{8}",
            _ => event.text.as_deref().unwrap_or_default(),
        };
        self.with(|view, session| text.chars().for_each(|c| view.type_char(session, c)));
    }

    fn open(&self, events: &ActiveEventLoop) -> Result<Screen> {
        let size = LogicalSize::new(WIDTH as f64, HEIGHT as f64);
        let window = Rc::new(events.create_window(Window::default_attributes().with_title(self.title()).with_inner_size(size))?);
        let context = Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
        let size = window.inner_size();
        Ok(Screen { window, surface, fit: Fit::new(size.width as usize, size.height as usize) })
    }

    fn stop(&mut self, events: &ActiveEventLoop, result: Result) {
        if self.result.is_ok() {
            self.result = result;
        }
        events.exit();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        match self.open(events) {
            Ok(screen) => self.screen = Some(screen),
            Err(e) => self.stop(events, Err(e)),
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.stop(events, Ok(())),
            WindowEvent::Resized(size) => {
                if let Some(screen) = &mut self.screen {
                    screen.fit = Fit::new(size.width as usize, size.height as usize);
                }
                self.lost = true;
            }
            WindowEvent::Occluded(hidden) => self.hidden = hidden,
            WindowEvent::Focused(false) => self.release(),
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(fit) = self.screen.as_ref().map(|s| s.fit) {
                    let (x, y) = fit.point(position.x, position.y);
                    self.with(|view, _| view.mouse_move(x, y));
                    self.moved = true;
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if self.moved
                    && let Err(e) = self.draw()
                {
                    return self.stop(events, Err(e));
                }
                let button = if button == MouseButton::Right { Button::Right } else { Button::Left };
                self.with(|view, session| match state {
                    ElementState::Pressed => view.mouse_down(session, button),
                    ElementState::Released => view.mouse_up(session),
                });
            }
            WindowEvent::KeyboardInput { event, .. } => self.key(&event),
            WindowEvent::RedrawRequested => {
                self.lost |= !std::mem::take(&mut self.due);
                if let Err(e) = self.draw() {
                    self.stop(events, Err(e));
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        match self.turn(Duration::ZERO) {
            Ok(true) => {}
            Ok(false) => {
                let reasons = self.players.iter().filter_map(|p| match self.driver.link(p.id) {
                    Some(Link::Closed(why)) if why != "logged out" => Some(format!("{}: {why}", p.name)),
                    _ => None,
                });
                let reasons: Vec<_> = reasons.collect();
                let result = if reasons.is_empty() { Ok(()) } else { Err(reasons.join("\n").into()) };
                self.stop(events, result);
            }
            Err(e) => self.stop(events, Err(e)),
        }
        let now = Instant::now();
        if now >= self.next {
            // Never tries to make up for frames that were missed.
            self.next = (self.next + FRAME).max(now);
            if let (Some(screen), false) = (&self.screen, self.hidden) {
                self.due = true;
                screen.window.request_redraw();
            }
        }
        events.set_control_flow(ControlFlow::WaitUntil(self.next));
    }
}

pub fn run(world: &World, files: &Files, mut driver: Driver, names: &[&str]) -> Result {
    let assets = driver.assets().clone();
    let (art, models) = art::load(world, files, &assets)?;
    let (wanted, requests) = channel();
    let (service, to) = (OnDemand::new(world.clone(), files.clone()), models.clone());
    thread::Builder::new().name("model loader".into()).spawn(move || load_models(&assets, service, &to, &requests))?;

    let players = names.iter().map(|&name| {
        let (credentials, options) = account(name.to_owned());
        Player { name: name.to_owned(), id: driver.add(credentials, options), view: None }
    });
    let players = players.collect();
    let next = Instant::now();
    let mut app = App { driver, players, shown: 0, art, models, wanted, asked: HashSet::new(), screen: None, hidden: false, moved: false, due: false, lost: true, presented: next, next, result: Ok(()) };
    app.show(0);
    EventLoop::new()?.run_app(&mut app)?;

    // Characters stay in the world for a minute unless they log out.
    for player in &app.players {
        if let Some(session) = app.driver.session_mut(player.id).filter(|s| s.is_in_game()) {
            session.logout();
        }
    }
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end && app.turn(Duration::from_millis(50))? {}
    app.result
}

#[cfg(test)]
mod tests {
    use super::{Fit, HEIGHT, WIDTH};

    #[test]
    fn fits_any_window() {
        let screen: Vec<u32> = (1..=(WIDTH * HEIGHT) as u32).collect();
        for (w, h) in [(WIDTH, HEIGHT), (WIDTH * 2, HEIGHT * 2), (1920, 1080), (300, 900), (1, 1), (1, 900)] {
            let fit = Fit::new(w, h);
            let mut window = vec![7; w * h];
            fit.draw(&screen, &mut window);
            let (x, y) = (fit.left + fit.width / 2, fit.top + fit.height / 2);
            let (sx, sy) = fit.point(x as f64 + 0.5, y as f64 + 0.5);
            let shown = window[y * w + x] as i32 - 1;
            assert!((shown % WIDTH as i32 - sx).abs() <= 1 + (WIDTH / fit.width) as i32, "{w}x{h}");
            assert!((shown / WIDTH as i32 - sy).abs() <= 1 + (HEIGHT / fit.height) as i32, "{w}x{h}");
        }
    }
}
