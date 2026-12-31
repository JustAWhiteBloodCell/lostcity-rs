//! Draws what a session sees, without needing a display.

use crate::{Result, art, check::Player};
use flate2::{Compression, write::ZlibEncoder};
use lc_cache::{Archive, Assets, unpack_file};
use lc_client::{CYCLE_MS, LoginError, Session, Status};
use lc_io::crc32;
use lc_net::{Driver, Files, OnDemand, SessionId, World, load_checksums};
use lc_render::RenderAssets;
use lc_view::{Button, Form, HEIGHT, Title, View, WIDTH};
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs,
    io::Write as _,
    sync::Arc,
    time::{Duration, Instant},
};

pub fn png(width: usize, height: usize, pixels: &[u32]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width * 3 + 1) * height);
    for row in pixels.chunks_exact(width) {
        raw.push(0);
        raw.extend(row.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    // Writing to memory does not fail.
    let data = encoder.write_all(&raw).and_then(|()| encoder.finish()).unwrap_or_default();

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend((width as u32).to_be_bytes());
    header.extend((height as u32).to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    for (kind, body) in [(b"IHDR", &header), (b"IDAT", &data), (b"IEND", &Vec::new())] {
        out.extend((body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(body);
        let crc = crc32(&out[start..]) as u32;
        out.extend(crc.to_be_bytes());
    }
    out
}

/// A view, and what it takes to get the models it asks for.
pub struct Studio {
    pub view: View,
    models: Arc<RenderAssets>,
    service: OnDemand,
}

impl Studio {
    pub fn new(world: &World, files: &Files, driver: &Driver) -> Result<Self> {
        let service = OnDemand::new(world.clone(), files.clone());
        let (art, models) = art::load(world, files, driver.assets(), |_, _| {})?;
        let mut view = View::new(art, models.clone());
        view.set_random(|| 0.5);
        view.hold_still([0; 5]);
        Ok(Studio { view, models, service })
    }

    /// Lets the game run for a moment and then draws it.
    fn settle(&mut self, p: &mut Player, id: SessionId) -> Result {
        let end = Instant::now() + Duration::from_millis(100);
        p.until("settling", id, 10, |_, _| Instant::now() >= end)?;
        let assets = p.driver.assets().clone();
        let session = p.driver.session_mut(id).ok_or("no session")?;
        self.draw(&assets, |v| {
            v.draw(session);
        })
    }

    /// Presses a mouse button at a point and lets it go, there or elsewhere.
    fn click(&mut self, p: &mut Player, id: SessionId, button: Button, points: &[i32]) -> Result {
        let &[x, y, ref to @ ..] = points else { return Err("needs a point".into()) };
        self.view.mouse_move(x, y);
        self.settle(p, id)?;
        p.act(id, |s| self.view.mouse_down(s, button))?;
        self.settle(p, id)?;
        if let &[x, y] = to {
            self.view.mouse_move(x, y);
            self.settle(p, id)?;
        }
        p.act(id, |s| self.view.mouse_up(s))?;
        self.settle(p, id)
    }

    /// Repeats a drawing until it no longer lacks any models.
    pub fn draw<T>(&mut self, assets: &Assets, mut draw: impl FnMut(&mut View) -> T) -> Result<T> {
        loop {
            let result = draw(&mut self.view);
            let wanted: Vec<_> = self.models.take_wanted().into_iter().map(|id| (Archive::Model, id)).collect();
            if wanted.is_empty() {
                return Ok(result);
            }
            self.service.fetch(&assets.index, &wanted, |_, id, data| self.models.add_model(id, data.and_then(|d| unpack_file(&d)).as_deref()))?;
        }
    }
}

fn numbers(text: &str) -> Result<Vec<i32>> {
    Ok(text.split(' ').map(str::parse).collect::<std::result::Result<_, _>>()?)
}

/// Takes steps on the title screen, where the fires are out so that it always looks the same.
fn title(world: &World, files: &Files, steps: &[&str]) -> Result {
    let archive = art::archive(world, files, &load_checksums(world)?, "title")?;
    let (mut title, mut form) = (Title::new(&archive, || 0.5)?, Form::default());
    for step in steps {
        let (verb, rest) = step.split_once(' ').unwrap_or((step, ""));
        match verb {
            "click" => {
                if let [x, y] = numbers(rest)?[..] {
                    form.click(x, y);
                }
            }
            // Ends with the enter key.
            "type" => {
                for c in rest.chars().chain(['\n']) {
                    form.type_char(c);
                }
            }
            "refuse" => form.refused(LoginError(rest.parse()?)),
            "connect" => form.connecting(),
            "shot" => {
                title.draw(&form, 0);
                fs::write(rest, png(WIDTH, HEIGHT, title.screen()))?;
            }
            _ => return Err(format!("unknown step {step}").into()),
        }
    }
    Ok(())
}

/// Logs in and takes the given steps. The name `-` stands for nobody, which leaves the title screen. `harness/reference.sh` understands the same ones, except for
/// `start`.
pub fn run(world: &World, files: &Files, connect: impl Fn() -> Result<Driver>, name: &str, script: &[&str]) -> Result {
    if name == "-" {
        return title(world, files, script);
    }
    let driver = connect()?;
    let assets = driver.assets().clone();
    let mut studio = Studio::new(world, files, &driver)?;
    let mut p = Player { driver, messages: HashMap::new() };
    let id = p.login_with(name, true)?;
    for step in script {
        let (verb, rest) = step.split_once(' ').unwrap_or((step, ""));
        match verb {
            "start" => p.start(id)?,
            "wait" => {
                let end = Instant::now() + Duration::from_millis(600 * rest.parse::<u64>()?);
                p.until("wait", id, 1000, |_, _| Instant::now() >= end)?;
            }
            "tab" => {
                let tab = rest.parse()?;
                p.act(id, |s| s.select_tab(tab))?;
            }
            "say" => p.act(id, |s| s.say(rest))?,
            "do" => p.act(id, |s| s.command(rest))?,
            "close" => p.act(id, Session::close_modal)?,
            "move" => {
                if let [x, y] = numbers(rest)?[..] {
                    studio.view.mouse_move(x, y);
                }
                studio.settle(&mut p, id)?;
            }
            "click" | "drag" => studio.click(&mut p, id, Button::Left, &numbers(rest)?)?,
            "menu" => studio.click(&mut p, id, Button::Right, &numbers(rest)?)?,
            "type" => {
                // Ends with the enter key.
                p.act(id, |s| rest.chars().chain(['\n']).for_each(|c| studio.view.type_char(s, c)))?;
                studio.settle(&mut p, id)?;
            }
            "drift" => studio.view.hold_still(numbers(rest)?.try_into().map_err(|_| "drift EAST NORTH YAW ANGLE SIZE")?),
            "shot" => {
                let session = p.driver.session_mut(id).ok_or("no session")?;
                studio.draw(&assets, |v| {
                    v.draw(session);
                })?;
                fs::write(rest, png(WIDTH, HEIGHT, studio.view.screen()))?;
            }
            "same" => {
                // Whether leaving out what should look the same really makes no difference.
                studio.settle(&mut p, id)?;
                for frame in 0..rest.parse::<u32>()? {
                    let session = p.driver.session_mut(id).ok_or("no session")?;
                    let screen = studio.view.draw(session).to_vec();
                    let anew = studio.view.redraw(session);
                    let wrong: Vec<_> = (0..screen.len()).filter(|&i| screen[i] != anew[i]).collect();
                    if let Some(first) = wrong.first() {
                        return Err(format!("frame {frame}: {} pixels are out of date, the first at {},{}", wrong.len(), first % WIDTH, first / WIDTH).into());
                    }
                    let next = Instant::now() + Duration::from_millis(CYCLE_MS);
                    p.until("next frame", id, 10, |_, _| Instant::now() >= next)?;
                }
                println!("nothing was out of date");
            }
            "time" => {
                // Frames at the usual pace, so that everything moves as it does in a window.
                let frames: u32 = rest.parse()?;
                studio.settle(&mut p, id)?;
                let mut spent = Duration::ZERO;
                for _ in 0..frames {
                    let next = Instant::now() + Duration::from_millis(CYCLE_MS);
                    let session = p.driver.session_mut(id).ok_or("no session")?;
                    let start = Instant::now();
                    studio.view.draw(session);
                    spent += start.elapsed();
                    p.until("next frame", id, 10, |_, _| Instant::now() >= next)?;
                }
                println!("{:.2} ms per frame", spent.as_secs_f64() * 1000.0 / frames as f64);
            }
            "interface" => {
                let (root, file) = rest.split_once(' ').ok_or("interface ID FILE.png")?;
                let root = root.parse()?;
                let session = p.driver.session(id).ok_or("no session")?;
                let canvas = studio.draw(&assets, |v| v.interface(session, root))?;
                fs::write(file, png(512, 334, canvas.pixels()))?;
            }
            "interfaces" => {
                let session = p.driver.session(id).ok_or("no session")?;
                let mut lines = String::new();
                for (root, _) in assets.interfaces.iter().filter(|(id, c)| c.layer == *id && !c.children().is_empty()) {
                    let canvas = studio.draw(&assets, |v| v.interface(session, root))?;
                    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|p| p.to_le_bytes()).collect();
                    writeln!(lines, "{root} {:08x}", crc32(&bytes))?;
                }
                fs::write(rest, lines)?;
            }
            _ => return Err(format!("unknown step {step}").into()),
        }
    }
    // Otherwise the character stays in the world for a minute, and cannot log in elsewhere.
    p.act(id, Session::logout)?;
    p.until("logout", id, 25, |s, _| *s.status() == Status::LoggedOut)
}
