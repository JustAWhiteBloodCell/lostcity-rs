//! Draws what a session sees, without needing a display.

use crate::{Result, check::Player};
use lc_cache::{Archive, Assets, unpack_file};
use lc_client::{Session, Status};
use lc_io::{JagFile, crc32};
use lc_net::{Driver, Files, OnDemand, World, SessionId, load_archive};
use lc_render::RenderAssets;
use lc_view::{Art, Button, HEIGHT, View, WIDTH};
use std::{
    collections::HashMap,
    fmt::Write,
    fs,
    sync::Arc,
    time::{Duration, Instant},
};

/// A PNG without compression: a megabyte per picture, but no dependency.
fn png(width: usize, height: usize, pixels: &[u32]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width * 3 + 1) * height);
    for row in pixels.chunks_exact(width) {
        raw.push(0);
        raw.extend(row.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
    }
    let mut data = vec![0x78, 0x01];
    let blocks = raw.chunks(0xffff);
    let last = blocks.len() - 1;
    for (i, block) in blocks.enumerate() {
        data.push((i == last) as u8);
        data.extend((block.len() as u16).to_le_bytes());
        data.extend((!(block.len() as u16)).to_le_bytes());
        data.extend(block);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), &v| ((a + v as u32) % 65521, (a + b + v as u32) % 65521));
    data.extend((b << 16 | a).to_be_bytes());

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

/// The files that drawing needs on top of what every session has.
pub fn art(world: &World, files: &Files, driver: &Driver) -> Result<(Arc<Art>, Arc<RenderAssets>)> {
    let assets = driver.assets();
    let jag = |name| -> Result<JagFile> { Ok(JagFile::new(load_archive(world, files, assets, name)?)?) };
    let art = Art::load(&jag("title")?, &jag("media")?, &jag("textures")?, &assets.interfaces)?;
    Ok((Arc::new(art), Arc::new(RenderAssets::new(assets.index.count(Archive::Model)))))
}

/// A view, and what it takes to get the models it asks for.
struct Studio {
    view: View,
    models: Arc<RenderAssets>,
    service: OnDemand,
}

impl Studio {
    fn new(world: &World, files: &Files, driver: &Driver) -> Result<Self> {
        let (art, models) = art(world, files, driver)?;
        let mut service = OnDemand::new(world.clone(), files.clone());
        let index = &driver.assets().index;
        let anims: Vec<_> = (0..index.count(Archive::Anim)).map(|i| (Archive::Anim, i as u16)).collect();
        service.fetch(index, &anims, |_, _, data| {
            if let Some(data) = data.and_then(|d| unpack_file(&d)) {
                models.add_anims(&data);
            }
        })?;
        driver.assets().config.set_frame_delays(models.frame_delays());
        let mut view = View::new(art, models.clone());
        view.set_random(|| 0.5);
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
    fn draw<T>(&mut self, assets: &Assets, mut draw: impl FnMut(&mut View) -> T) -> Result<T> {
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

/// Logs in and takes the given steps. `harness/reference.sh` understands the same ones, except for
/// `start`.
pub fn run(world: &World, files: &Files, driver: Driver, name: &str, script: &[&str]) -> Result {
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
            "shot" => {
                let session = p.driver.session_mut(id).ok_or("no session")?;
                studio.draw(&assets, |v| {
                    v.draw(session);
                })?;
                fs::write(rest, png(WIDTH, HEIGHT, studio.view.screen()))?;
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
