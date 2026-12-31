//! A window to play in. It shows one session at a time, while the others carry on without the cost of
//! drawing.

use crate::{Result, account, art};
use lc_cache::{Archive, Assets, unpack_file};
use lc_client::{CYCLE_MS, Credentials, Failure, Hands, Options, Session, Status};
use lc_net::{Driver, Files, Link, OnDemand, Policy, SessionId, World, load_assets, load_checksums};
use lc_render::RenderAssets;
use lc_view::{Art, Button, Form, HEIGHT, Key, Request, Title, View, WIDTH, noise, starting};
use softbuffer::{Context, Surface};
#[cfg(feature = "sound")]
use {crate::sound::Sound, lc_sound::Ear};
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

/// Stands in for the sound of a client that is built without it.
#[cfg(not(feature = "sound"))]
mod quiet {
    use super::*;
    use lc_client::Event;

    #[derive(Default)]
    pub struct Ear {}

    impl Ear {
        pub fn hear(&mut self, _: &Event) {}
        pub fn ignore(&mut self) {}
    }

    pub struct Sound;

    impl Sound {
        pub fn new(_: &World, _: &Files, _: &Arc<Assets>) -> Result<Self> {
            Err("this client was built without it".into())
        }
        pub fn change(&mut self, _: Option<&Session>, _: &Ear) {}
        pub fn turn(&mut self, _: Option<&Session>, _: &mut Ear, _: i32) {}
    }
}
#[cfg(not(feature = "sound"))]
use quiet::{Ear, Sound};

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

/// Downloads all music, so that it is there when it is to play.
fn load_all_music(assets: &Assets, mut service: OnDemand) {
    let files: Vec<_> = (0..assets.index.count(Archive::Midi) as u16).map(|id| (Archive::Midi, id)).collect();
    if let Err(e) = service.fetch(&assets.index, &files, |_, _, _| {}) {
        eprintln!("music: {e}");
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

/// What the thread that loads everything has to tell.
enum News {
    /// Comes first, so that there is something to look at.
    Title(Box<Title>),
    Progress(String, i32),
    Ready(Box<Game>),
}

/// Everything that playing takes.
struct Game {
    driver: Driver,
    art: Arc<Art>,
    models: Arc<RenderAssets>,
    wanted: Sender<Vec<u16>>,
    /// Models on their way.
    asked: HashSet<u16>,
    /// What the server is and where files go, for the sound.
    source: (World, Files),
}

impl Game {
    fn view<'a>(&self, view: &'a mut Option<View>) -> &'a mut View {
        view.get_or_insert_with(|| View::new(self.art.clone(), self.models.clone()))
    }
}

/// A place for a character.
#[derive(Default)]
struct Seat {
    form: Form,
    /// While logged in, or trying to.
    id: Option<SessionId>,
    /// Made when it is first shown in the game.
    view: Option<View>,
    ear: Ear,
}

struct Screen {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    fit: Fit,
}

struct App {
    news: Receiver<News>,
    /// What is being loaded, and how much of everything is there.
    progress: (String, i32),
    title: Option<Title>,
    game: Option<Game>,
    mute: bool,
    sound: Option<Sound>,
    /// Cycle up to which there has been sound.
    heard: i64,
    seats: Vec<Seat>,
    shown: usize,
    screen: Option<Screen>,
    hidden: bool,
    /// Whether the mouse moved since the last frame, which decides what a click does.
    moved: bool,
    /// Where it is on the screen.
    mouse: (i32, i32),
    /// Whether we asked for a redraw. If not, the window lost what it showed.
    due: bool,
    lost: bool,
    started: Instant,
    presented: Instant,
    /// The next cycle, and the next frame.
    next: Instant,
    frame: Instant,
    /// Whether the window has the keyboard, and when we last looked at how much memory we take.
    focused: bool,
    measured: Instant,
    result: Result,
}

impl App {
    /// Shows another seat. The first one that is not taken yet can be too.
    fn show(&mut self, index: usize) {
        let index = index.min(self.seats.len());
        self.release();
        if index == self.seats.len() {
            self.seats.push(Seat::default());
        }
        if let Some(game) = &mut self.game {
            for (seat, on) in [(self.shown, false), (index, true)] {
                if let Some(id) = self.seats[seat].id {
                    game.driver.animate(id, on);
                }
            }
        }
        self.shown = index;
        self.lost = true;
        let (x, y) = self.mouse;
        self.with(|view, _| view.mouse_move(x, y));
        self.tune();
    }

    /// Goes over to the music of the seat that is shown.
    fn tune(&mut self) {
        let (Some(game), Some(sound), seat) = (&self.game, &mut self.sound, &self.seats[self.shown]) else { return };
        sound.change(seat.id.and_then(|id| game.driver.session(id)).filter(|s| s.is_in_game()), &seat.ear);
    }

    fn cycle(&self) -> i64 {
        (self.started.elapsed().as_millis() as u64 / CYCLE_MS) as i64
    }

    /// Lets the time since the last call be heard.
    fn listen(&mut self) {
        let cycle = self.cycle();
        let cycles = cycle - std::mem::replace(&mut self.heard, cycle);
        for (i, seat) in self.seats.iter_mut().enumerate() {
            match (&mut self.sound, &self.game) {
                (Some(sound), Some(game)) if i == self.shown => {
                    let session = seat.id.and_then(|id| game.driver.session(id)).filter(|s| s.is_in_game());
                    if cycles > 0 {
                        sound.turn(session, &mut seat.ear, cycles as i32);
                    }
                }
                _ => seat.ear.ignore(),
            }
        }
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
        let (Some(game), seat) = (&mut self.game, &mut self.seats[self.shown]) else { return };
        let view = game.view(&mut seat.view);
        if let Some(session) = seat.id.and_then(|id| game.driver.session_mut(id)).filter(|s| s.is_in_game()) {
            act(view, session);
        }
    }

    /// Logs in with what the form of a seat says.
    fn login(&mut self, seat: usize, patient: bool) {
        let (Some(game), seat, shown) = (&mut self.game, &mut self.seats[seat], seat == self.shown) else { return };
        seat.form.connecting();
        let credentials = Credentials { username: seat.form.name.clone(), password: seat.form.password.clone() };
        let id = if patient { game.driver.add(credentials, Options::default()) } else { game.driver.login(credentials, Options::default()) };
        game.driver.animate(id, shown);
        seat.id = Some(id);
    }

    /// Tells the servers what the player does. Only one seat at a time has their attention.
    fn report(&mut self) {
        let Some(game) = &mut self.game else { return };
        for (i, seat) in self.seats.iter_mut().enumerate() {
            let focused = i == self.shown && self.focused;
            let Some(session) = seat.id.and_then(|id| game.driver.session_mut(id)) else { continue };
            match &seat.view {
                Some(view) => view.watch(session, focused),
                None => session.watch(Hands { mouse: (-1, -1), focused, ..Hands::default() }),
            }
        }
    }

    /// Does what debug commands ask for.
    fn serve(&mut self) {
        let (Some(game), seat) = (&mut self.game, &mut self.seats[self.shown]) else { return };
        let (Some(view), Some(id)) = (&mut seat.view, seat.id) else { return };
        match view.take_request() {
            Some(Request::Drop) => game.driver.disconnect(id),
            Some(Request::Music) => {
                let (assets, service) = (game.driver.assets().clone(), OnDemand::new(game.source.0.clone(), game.source.1.clone()));
                if let Err(e) = thread::Builder::new().name("music".into()).spawn(move || load_all_music(&assets, service)) {
                    eprintln!("music: {e}");
                }
            }
            None => {}
        }
        if view.shows_rate() && self.measured.elapsed() > Duration::from_secs(1) {
            self.measured = Instant::now();
            view.set_memory(crate::swarm::usage().0);
        }
    }

    fn title(&self) -> String {
        if self.title.is_none() && !self.progress.0.is_empty() {
            // There is no font to write it on the screen with yet.
            return format!("{} - Lost City", self.progress.0);
        }
        let seat = &self.seats[self.shown];
        let name = if seat.id.is_some() { format!("{} - ", seat.form.name) } else { String::new() };
        match self.seats.len() {
            1 => format!("{name}Lost City"),
            n => format!("{name}F{} of {n} - Lost City", self.shown + 1),
        }
    }

    fn draw(&mut self) -> Result {
        self.moved = false;
        let (title, cycle) = (self.title(), self.cycle());
        let Some(screen) = &mut self.screen else { return Ok(()) };
        if screen.window.title() != title {
            screen.window.set_title(&title);
        }
        let seat = &mut self.seats[self.shown];
        let session = self.game.as_mut().zip(seat.id).and_then(|(game, id)| game.driver.session_mut(id));
        // Someone who was in the game before keeps looking at it while the connection is mended.
        let entered = session.filter(|s| s.is_in_game() || s.game().me.appearance.is_some());
        let bare;
        let (pixels, changed) = match (entered, &mut self.title) {
            (Some(session), _) => {
                let Some(view) = &mut seat.view else { return Ok(()) };
                if session.is_in_game() {
                    view.draw(session);
                } else {
                    view.notice(&["Connection lost", "Please wait - attempting to reestablish"]);
                }
                (view.screen(), view.changed())
            }
            (None, Some(title)) => {
                match &self.game {
                    Some(_) => title.draw(&seat.form, cycle),
                    None => title.loading(&self.progress.0, self.progress.1, cycle),
                }
                (title.screen(), title.changed())
            }
            (None, None) => {
                bare = starting(self.progress.1);
                (&bare[..], false)
            }
        };
        let (w, h) = screen.fit.size;
        // A request of the system to redraw can hide behind one of ours, so never wait for long.
        let show = changed || self.lost || self.presented.elapsed() > Duration::from_secs(1);
        if show && let (Some(w), Some(h)) = (NonZeroU32::new(w as u32), NonZeroU32::new(h as u32)) {
            (self.lost, self.presented) = (false, Instant::now());
            screen.surface.resize(w, h).map_err(|e| e.to_string())?;
            let mut buffer = screen.surface.buffer_mut().map_err(|e| e.to_string())?;
            screen.fit.draw(pixels, &mut buffer);
            screen.window.pre_present_notify();
            buffer.present().map_err(|e| e.to_string())?;
        }

        if let Some(game) = &mut self.game {
            game.asked.retain(|&id| !game.models.has_model(id));
            let new: Vec<_> = game.models.take_wanted().into_iter().filter(|&id| game.asked.insert(id)).collect();
            if !new.is_empty() {
                game.wanted.send(new)?;
            }
        }
        Ok(())
    }

    /// Takes in what has been loaded.
    fn learn(&mut self) {
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Title(title) => self.title = Some(*title),
                News::Progress(what, percent) => self.progress = (what, percent),
                News::Ready(game) => {
                    if !self.mute {
                        let (world, files) = &game.source;
                        match Sound::new(world, files, game.driver.assets()) {
                            Ok(sound) => self.sound = Some(sound),
                            Err(e) => eprintln!("no sound: {e}"),
                        }
                    }
                    self.game = Some(*game);
                    self.tune();
                    for seat in 0..self.seats.len() {
                        if !self.seats[seat].form.name.is_empty() {
                            self.login(seat, true);
                        }
                    }
                }
            }
            self.lost = true;
        }
    }

    /// Lets the sessions run, and takes those that ended back to the title screen.
    fn turn(&mut self, wait: Duration) -> Result {
        let Some(game) = &mut self.game else { return Ok(()) };
        for id in game.driver.turn(wait)? {
            let mut seat = self.seats.iter_mut().find(|s| s.id == Some(id));
            if let Some(session) = game.driver.session_mut(id) {
                while let Some(event) = session.next_event() {
                    if let Some(seat) = &mut seat {
                        seat.ear.hear(&event);
                    }
                }
            }
        }
        let mut back = false;
        for (i, seat) in self.seats.iter_mut().enumerate() {
            let Some(id) = seat.id else { continue };
            if seat.view.is_none() && i == self.shown && game.driver.session(id).is_some_and(Session::is_in_game) {
                game.view(&mut seat.view);
            }
            if !matches!(game.driver.link(id), Some(Link::Closed(_))) {
                continue;
            }
            match game.driver.remove(id).as_ref().map(Session::status) {
                Some(Status::LoggedOut) => seat.form = Form::default(),
                Some(&Status::Failed(Failure::Login(why))) => seat.form.refused(why),
                _ => seat.form.unreachable(),
            }
            (seat.id, seat.view, seat.ear) = (None, None, Ear::default());
            self.lost = true;
            back |= i == self.shown;
        }
        if back {
            self.tune();
        }
        Ok(())
    }

    /// Whether the title screen is there and takes input.
    fn on_title(&self) -> bool {
        self.game.is_some() && self.seats[self.shown].id.is_none()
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
            Pressed::Named(NamedKey::Tab) => "\t",
            _ => event.text.as_deref().unwrap_or_default(),
        };
        if self.on_title() {
            // Everything after the enter key would be for something else.
            if text.chars().any(|c| self.seats[self.shown].form.type_char(c)) {
                self.login(self.shown, false);
            }
        } else {
            self.with(|view, session| text.chars().for_each(|c| view.type_char(session, c)));
        }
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
            WindowEvent::Focused(focused) => {
                self.focused = focused;
                if !focused {
                    self.release();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.mouse = (-1, -1);
                self.with(|view, _| view.mouse_move(-1, -1));
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(fit) = self.screen.as_ref().map(|s| s.fit) {
                    let (x, y) = fit.point(position.x, position.y);
                    self.mouse = (x, y);
                    self.with(|view, _| view.mouse_move(x, y));
                    self.moved = true;
                }
            }
            WindowEvent::MouseInput { state, button, .. } if self.on_title() => {
                let click = (state, button) == (ElementState::Pressed, MouseButton::Left);
                if click && self.seats[self.shown].form.click(self.mouse.0, self.mouse.1) {
                    self.login(self.shown, false);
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
        self.learn();
        if let Err(e) = self.turn(Duration::ZERO) {
            self.stop(events, Err(e));
        }
        self.listen();
        let now = Instant::now();
        if now >= self.next {
            // Never tries to make up for frames that were missed.
            self.next = (self.next + FRAME).max(now);
            self.report();
            self.serve();
            let rate = self.seats[self.shown].view.as_ref().map_or(50, View::rate);
            if let (Some(screen), false, true) = (&self.screen, self.hidden, now >= self.frame) {
                // At full speed there is a frame in every cycle.
                self.frame = if rate >= 50 { now } else { (self.frame + Duration::from_secs(1) / rate).max(now) };
                self.due = true;
                screen.window.request_redraw();
            }
        }
        events.set_control_flow(ControlFlow::WaitUntil(self.next));
    }
}

/// Loads everything there is to load, in the order of the original.
fn load(world: &World, files: &Files, news: &Sender<News>, titled: &mut bool) -> Result<Game> {
    let progress = |what: &str, percent| {
        // Nobody listens any more once the window is closed.
        let _ = news.send(News::Progress(what.to_owned(), percent));
    };
    progress("Connecting to web server", 20);
    let checksums = load_checksums(world)?;
    if !*titled {
        let title = Title::new(&art::archive(world, files, &checksums, "title")?, noise())?;
        *titled = news.send(News::Title(Box::new(title))).is_ok();
    }
    // Fetched one by one to tell about each; what comes later finds them on disk.
    for (what, percent, name) in [("config", 30, "config"), ("interface", 35, "interface"), ("2d graphics", 40, "media"), ("textures", 45, "textures"), ("update list", 60, "versionlist")] {
        progress(&format!("Requesting {what}"), percent);
        art::archive(world, files, &checksums, name)?;
    }
    let assets = Arc::new(load_assets(world, files, checksums)?);
    let driver = Driver::new(world, assets.clone(), files.clone(), Policy::default())?;
    let (art, models) = art::load(world, files, &assets, progress)?;
    progress("Preparing game engine", 100);
    let (wanted, requests) = channel();
    let (service, to) = (OnDemand::new(world.clone(), files.clone()), models.clone());
    thread::Builder::new().name("model loader".into()).spawn(move || load_models(&assets, service, &to, &requests))?;
    Ok(Game { driver, art, models, wanted, asked: HashSet::new(), source: (world.clone(), files.clone()) })
}

/// Tries to load everything until that succeeds.
fn load_all(world: &World, files: &Files, news: &Sender<News>) {
    let mut titled = false;
    for wait in (5..).step_by(5) {
        match load(world, files, news, &mut titled) {
            Ok(game) => return drop(news.send(News::Ready(Box::new(game)))),
            Err(e) => eprintln!("{e}"),
        }
        for left in (1..=wait.min(60)).rev() {
            if news.send(News::Progress(format!("Error loading - Will retry in {left} secs."), 10)).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
    }
}

/// Opens the window. Characters with a name log in by themselves.
pub fn run(world: &World, files: &Files, names: &[&str], mute: bool) -> Result {
    let (sender, news) = channel();
    let (world, files) = (world.clone(), files.clone());
    thread::Builder::new().name("loader".into()).spawn(move || load_all(&world, &files, &sender))?;

    let seat = |&name: &&str| {
        let (credentials, _) = account(name.to_owned());
        Seat { form: Form::new(credentials.username, credentials.password), ..Seat::default() }
    };
    let mut seats: Vec<_> = names.iter().map(seat).collect();
    if seats.is_empty() {
        seats.push(Seat::default());
    }
    let started = Instant::now();
    let mut app = App {
        news,
        progress: (String::new(), 0),
        title: None,
        game: None,
        mute,
        sound: None,
        heard: 0,
        seats,
        shown: 0,
        screen: None,
        hidden: false,
        moved: false,
        mouse: (0, 0),
        due: false,
        lost: true,
        started,
        presented: started,
        next: started,
        frame: started,
        focused: true,
        measured: started,
        result: Ok(()),
    };
    EventLoop::new()?.run_app(&mut app)?;

    // Characters stay in the world for a minute unless they log out.
    if let Some(game) = &mut app.game {
        for id in app.seats.iter().filter_map(|s| s.id) {
            if let Some(session) = game.driver.session_mut(id).filter(|s| s.is_in_game()) {
                session.logout();
            }
        }
    }
    let playing = |app: &App| app.seats.iter().filter_map(|s| s.id).any(|id| app.game.as_ref().and_then(|g| g.driver.session(id)).is_some_and(Session::is_in_game));
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end && playing(&app) {
        app.turn(Duration::from_millis(50))?;
    }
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
