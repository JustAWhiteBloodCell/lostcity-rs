//! The title screen: what it looks like, and the form to log in with. One picture serves every
//! character, while each has a form of its own.

use crate::{
    Missing,
    view::{HEIGHT, WIDTH, copy},
};
use jpeg_decoder::{Decoder, PixelFormat};
use lc_client::LoginError;
use lc_io::JagFile;
use lc_render::{Canvas, FLAMES, Flames, Font, IndexedSprite, Sprite};

const YELLOW: u32 = 0xffff00;
const WHITE: u32 = 0xffffff;
const BAR: u32 = 0x8c1111;

/// The panel in the middle, with its place on the screen.
const PANEL: (i32, i32) = (202, 171);
const PANEL_SIZE: (i32, i32) = (360, 200);
const FIRES: [(i32, i32); 2] = [(0, 0), (637, 0)];
/// Where the logo may go.
const TOP: [i32; 4] = [128, 0, 637, 171];

const MAX_NAME: usize = 12;
const MAX_PASSWORD: usize = 20;
const TYPED: &str = "!\"£$%^&*()-_=+[{]};:'@#~,<.>/?\\| ";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Welcome,
    Login,
    NewUser,
}

/// What one is asked before the game begins.
#[derive(Debug, Clone, Default)]
pub struct Form {
    page: Page,
    pub name: String,
    pub password: String,
    /// Whether what is typed goes to the password.
    second: bool,
    message: [String; 2],
    /// Whether a login is under way. Nothing can be changed meanwhile.
    busy: bool,
}

/// Whether a point is on a button with this centre, on the screen.
fn on_button((x, y): (i32, i32), centre: (i32, i32)) -> bool {
    (x - centre.0).abs() <= 75 && (y - centre.1).abs() <= 20
}

impl Form {
    /// Filled in already.
    pub fn new(name: String, password: String) -> Self {
        Form { name, password, ..Form::default() }
    }

    fn say(&mut self, first: &str, second: &str) {
        self.page = Page::Login;
        self.busy = false;
        self.message = [first.to_owned(), second.to_owned()];
    }

    /// Shows that a login is under way.
    pub fn connecting(&mut self) {
        self.say("", "Connecting to server...");
        self.busy = true;
    }

    pub fn is_connecting(&self) -> bool {
        self.busy
    }

    /// Tells why the server refused.
    pub fn refused(&mut self, LoginError(code): LoginError) {
        let [first, second] = match code {
            3 => ["", "Invalid username or password."],
            4 => ["Your account has been disabled.", "Please check your message-centre for details."],
            5 => ["Your account is already logged in.", "Try again in 60 secs..."],
            6 => ["RuneScape has been updated!", "Please reload this page."],
            7 => ["This world is full.", "Please use a different world."],
            8 => ["Unable to connect.", "Login server offline."],
            9 => ["Login limit exceeded.", "Too many connections from your address."],
            10 => ["Unable to connect.", "Bad session id."],
            11 => ["Login server rejected session.", "Please try again."],
            12 => ["You need a members account to login to this world.", "Please subscribe, or use a different world."],
            13 => ["Could not complete login.", "Please try using a different world."],
            14 => ["The server is being updated.", "Please wait 1 minute and try again."],
            16 => ["Login attempts exceeded.", "Please wait 1 minute and try again."],
            17 => ["You are standing in a members-only area.", "To play on this world move to a free area first"],
            20 => ["Invalid loginserver requested", "Please try using a different world."],
            21 => ["You have only just left another world", "Please wait a moment and try again."],
            _ => ["Unexpected server response", "Please try using a different world."],
        };
        self.say(first, second);
    }

    /// Tells that there is no connection.
    pub fn unreachable(&mut self) {
        self.say("", "Error connecting to server.");
    }

    /// A click on the screen. Returns whether that asks to log in.
    pub fn click(&mut self, x: i32, y: i32) -> bool {
        let at = (x, y);
        match self.page {
            _ if self.busy => {}
            Page::Welcome if on_button(at, (462, 291)) => {
                self.say("", "Enter your username & password.");
                self.second = false;
            }
            Page::Welcome if on_button(at, (302, 291)) => self.page = Page::NewUser,
            Page::Login if (251..266).contains(&y) => self.second = false,
            Page::Login if (266..281).contains(&y) => self.second = true,
            Page::Login if on_button(at, (302, 321)) => return true,
            Page::Login if on_button(at, (462, 321)) => *self = Form::default(),
            Page::NewUser if on_button(at, (382, 321)) => self.page = Page::Welcome,
            _ => {}
        }
        false
    }

    /// A typed character. Returns whether that asks to log in: unlike in the original, the enter key
    /// does so after the password.
    pub fn type_char(&mut self, c: char) -> bool {
        if self.page != Page::Login || self.busy {
            return false;
        }
        let (text, limit) = if self.second { (&mut self.password, MAX_PASSWORD) } else { (&mut self.name, MAX_NAME) };
        match c {
            '\u{8}' => {
                text.pop();
            }
            '\n' | '\r' if self.second => return true,
            '\t' | '\n' | '\r' => self.second = !self.second,
            _ if (c.is_ascii_alphanumeric() || TYPED.contains(c)) && text.chars().count() < limit => text.push(c),
            _ => {}
        }
        false
    }
}

/// Draws the title screen.
pub struct Title {
    bold: Font,
    panel_back: IndexedSprite,
    button: IndexedSprite,
    /// What is behind the fires.
    behind: [Sprite; 2],
    flames: Flames,
    /// Cycle in which the fires last changed.
    burnt: i64,
    panel: Canvas,
    fires: [Canvas; 2],
    screen: Vec<u32>,
    changed: bool,
}

/// The left half of the picture. The right half is its mirror image.
fn background(title: &JagFile) -> Option<Sprite> {
    let data = title.read("title.dat").ok()?;
    let mut decoder = Decoder::new(&data[..]);
    let pixels = decoder.decode().ok()?;
    let info = decoder.info().filter(|i| i.pixel_format == PixelFormat::RGB24)?;
    let pixels = pixels.as_chunks::<3>().0.iter().map(|&[r, g, b]| u32::from_be_bytes([0, r, g, b])).collect();
    Sprite::new(info.width.into(), info.height.into(), pixels)
}

impl Title {
    /// From the `title` archive. `random` gives numbers from 0 up to 1.
    pub fn new(title: &JagFile, random: impl FnMut() -> f64 + Send + 'static) -> Result<Self, Missing> {
        let missing = |name: &str| Missing(name.to_owned());
        let indexed = |name: &str, n| IndexedSprite::load(title, name, n).ok_or_else(|| missing(name));

        let mut back = Canvas::new(WIDTH, HEIGHT);
        let mut half = background(title).ok_or_else(|| missing("title.dat"))?;
        half.draw_opaque(&mut back, 0, 0);
        half.hflip();
        half.draw_opaque(&mut back, 382, 0);
        let logo = Sprite::load(title, "logo", 0).ok_or_else(|| missing("logo"))?;
        back.set_clip(TOP[0], TOP[1], TOP[2], TOP[3]);
        logo.draw(&mut back, 382 - logo.frame.width as i32 / 2, 18);

        // The box has round corners that show what is behind.
        let mut panel = Canvas::new(PANEL_SIZE.0 as usize, PANEL_SIZE.1 as usize);
        if let Some(back) = Sprite::new(WIDTH, HEIGHT, back.pixels().to_vec()) {
            back.draw_opaque(&mut panel, -PANEL.0, -PANEL.1);
        }
        let behind = FIRES.map(|(x, _)| {
            let rows = back.pixels().as_chunks::<WIDTH>().0.iter().take(FLAMES.1);
            Sprite::new(FLAMES.0, FLAMES.1, rows.flat_map(|row| &row[x as usize..][..FLAMES.0]).copied().collect()).unwrap_or_default()
        });
        let runes = (0..12).map(|n| indexed("runes", n)).collect::<Result<_, _>>()?;
        Ok(Title {
            bold: Font::load(title, "b12_full", false).ok_or_else(|| missing("b12_full"))?,
            panel_back: indexed("titlebox", 0)?,
            button: indexed("titlebutton", 0)?,
            behind,
            flames: Flames::new(runes, random),
            burnt: 0,
            panel,
            fires: std::array::from_fn(|_| Canvas::new(FLAMES.0, FLAMES.1)),
            screen: back.into_pixels(),
            changed: true,
        })
    }

    pub fn screen(&self) -> &[u32] {
        &self.screen
    }

    /// Whether the screen looks different from the one before it.
    pub fn changed(&self) -> bool {
        self.changed
    }

    fn finish(&mut self, cycle: i64) {
        self.changed = copy(&mut self.screen, &self.panel, PANEL);
        if cycle - self.burnt >= 2 {
            self.burnt = cycle;
            self.flames.burn(cycle);
            for (fire, behind) in self.fires.iter_mut().zip(&self.behind) {
                behind.draw_opaque(fire, 0, 0);
            }
            self.flames.draw(self.fires.each_mut());
            for (fire, at) in self.fires.iter().zip(FIRES) {
                self.changed |= copy(&mut self.screen, fire, at);
            }
        }
    }

    /// Draws a form. Cycles take 20 ms.
    pub fn draw(&mut self, form: &Form, cycle: i64) {
        let canvas = &mut self.panel;
        self.panel_back.draw(canvas, 0, 0);
        let (bold, back) = (&self.bold, &self.button);
        let line = |canvas: &mut Canvas, text: &str, y, rgb| bold.draw_tagged_centred(canvas, text, 180, y, rgb, true);
        let button = |canvas: &mut Canvas, text: &str, x, y| {
            back.draw(canvas, x - 73, y - 20);
            bold.draw_tagged_centred(canvas, text, x, y + 5, WHITE, true);
        };
        match form.page {
            Page::Welcome => {
                line(canvas, "Welcome to RuneScape", 80, YELLOW);
                button(canvas, "New User", 100, 120);
                button(canvas, "Existing User", 260, 120);
            }
            Page::Login => {
                let [first, second] = &form.message;
                if first.is_empty() {
                    line(canvas, second, 53, YELLOW);
                } else {
                    line(canvas, first, 45, YELLOW);
                    line(canvas, second, 60, YELLOW);
                }
                let mark = |here: bool| if here && cycle % 40 < 20 { "@yel@|" } else { "" };
                bold.draw_tagged(canvas, &format!("Username: {}{}", form.name, mark(!form.second)), 90, 90, WHITE, true);
                let stars = "*".repeat(form.password.chars().count());
                bold.draw_tagged(canvas, &format!("Password: {stars}{}", mark(form.second)), 92, 105, WHITE, true);
                if !form.busy {
                    button(canvas, "Login", 100, 150);
                    button(canvas, "Cancel", 260, 150);
                }
            }
            Page::NewUser => {
                line(canvas, "Create a free account", 40, YELLOW);
                let text = [
                    "To create a new account you need to",
                    "go back to the main RuneScape webpage",
                    "and choose the red 'create account'",
                    "button at the top right of that page.",
                ];
                for (y, text) in (65..).step_by(15).zip(text) {
                    line(canvas, text, y, WHITE);
                }
                button(canvas, "Cancel", 180, 150);
            }
        }
        self.finish(cycle);
    }

    /// Draws how far loading has come.
    pub fn loading(&mut self, message: &str, percent: i32, cycle: i64) {
        self.bold.draw_centred(&mut self.panel, "RuneScape is loading - please wait...", 180, 54, WHITE);
        bar(&mut self.panel, 180, 62, percent);
        self.bold.draw_centred(&mut self.panel, message, 180, 85, WHITE);
        self.finish(cycle);
    }
}

fn bar(canvas: &mut Canvas, middle: i32, y: i32, percent: i32) {
    let done = percent.clamp(0, 100) * 3;
    canvas.draw_rect(middle - 152, y, 304, 34, BAR);
    canvas.draw_rect(middle - 151, y + 1, 302, 32, 0);
    canvas.fill_rect(middle - 150, y + 2, done, 30, BAR);
    canvas.fill_rect(middle - 150 + done, y + 2, 300 - done, 30, 0);
}

/// The screen while not even the title screen is there.
pub fn starting(percent: i32) -> Vec<u32> {
    let mut canvas = Canvas::new(WIDTH, HEIGHT);
    bar(&mut canvas, WIDTH as i32 / 2, HEIGHT as i32 / 2 - 18, percent);
    canvas.into_pixels()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_all(form: &mut Form, text: &str) -> bool {
        text.chars().fold(false, |_, c| form.type_char(c))
    }

    #[test]
    fn logs_in_by_mouse_or_by_keyboard() {
        let mut form = Form::default();
        assert!(!type_all(&mut form, "nothing takes this\n"));
        assert!(form.name.is_empty());
        assert!(!form.click(462, 291));
        assert!(!type_all(&mut form, "a name that is too long\n"));
        assert_eq!(form.name, "a name that ");
        assert!(!type_all(&mut form, "secreet\u{8}\u{8}t\t\u{8}"));
        assert_eq!((form.name.as_str(), form.password.as_str()), ("a name that", "secret"));
        assert!(!form.click(300, 270));
        assert!(form.type_char('\n'));
        assert!(form.click(302, 321));

        form.connecting();
        assert!(!form.click(302, 321) && !form.click(462, 321) && !form.type_char('\n'));
        form.refused(LoginError(3));
        assert_eq!(form.message[1], "Invalid username or password.");
        assert_eq!(form.name, "a name that");
        assert!(!form.click(462, 321));
        assert_eq!((form.page, form.name.as_str()), (Page::Welcome, ""));
    }

    #[test]
    fn new_users_can_go_back() {
        let mut form = Form::default();
        assert!(!form.click(302, 291));
        assert_eq!(form.page, Page::NewUser);
        assert!(!form.click(462, 321));
        assert_eq!(form.page, Page::NewUser);
        assert!(!form.click(382, 321));
        assert_eq!(form.page, Page::Welcome);
    }
}
