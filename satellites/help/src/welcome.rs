//! The screen a new user meets: the handful of moves that make the rest findable, and any missing basics.
//! Seiza opens it once, on the first start (`seiza-help --welcome`).

use std::process::Command;

use seiza_common::draw::{shared_font, Canvas, Text};
use seiza_common::kit;
use seiza_common::palette::{palette, rgba};

// shortcut: the default keys as written; someone who has rebound them already knows their way around
const STEPS: [(&str, &str); 8] = [
    ("Super + Enter", "open a terminal"),
    ("Super + L", "find and open an app"),
    ("Super + drag the sky", "move around; your windows stay where you put them"),
    ("Super + scroll", "zoom in and out"),
    ("Super + N", "a new star: a fresh place for more windows"),
    ("Super + O", "see every star, click one to fly there"),
    ("Super + Q", "close a window"),
    ("Super + H", "all the keys, any time"),
];

/// What this machine has, as far as the basics go.
struct Facts {
    pacman: bool,
    kitty: bool,
    wpctl: bool,
    udiskie: bool,
    wifi: bool,      // there is a Wi-Fi card
    other_net: bool, // something other than NetworkManager runs the network
    nm: bool,        // NetworkManager is installed and running
    bt: bool,        // there is a Bluetooth adapter
    bt_on: bool,     // bluez is installed and running
}

/// A basic that is missing, and the commands that bring it.
struct Need {
    what: &'static str,
    run: &'static [&'static str],
    button: bool, // a button can run it: it needs a terminal
}

fn missing(f: &Facts) -> Vec<Need> {
    // shortcut: the commands are Arch's; other distributions are told nothing
    if !f.pacman {
        return vec![];
    }
    let need = |gone: bool, what, run| gone.then_some(Need { what, run, button: f.kitty });
    [
        need(!f.kitty, "no terminal (Super + Enter opens kitty)", &["sudo pacman -S --needed kitty"]),
        need(!f.wpctl, "no sound controls", &["sudo pacman -S --needed wireplumber"]),
        need(!f.udiskie, "USB sticks do not mount by themselves (from the next login)", &["sudo pacman -S --needed udiskie"]),
        need(f.wifi && !f.nm && !f.other_net, "Wi-Fi has nothing running it", &["sudo pacman -S --needed networkmanager", "sudo systemctl enable --now NetworkManager"]),
        need(f.bt && !f.bt_on, "Bluetooth is switched off", &["sudo pacman -S --needed bluez bluez-utils", "sudo systemctl enable --now bluetooth"]),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn look() -> Facts {
    let has = |bin: &str| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()));
    // with several units, true if any one of them is running
    let active = |units: &[&str]| Command::new("systemctl").args(["is-active", "--quiet"]).args(units).status().is_ok_and(|s| s.success());
    let any = |dir: &str, want: &str| std::fs::read_dir(dir).is_ok_and(|d| d.flatten().any(|e| e.path().join(want).exists()));
    Facts {
        pacman: has("pacman"),
        kitty: has("kitty"),
        wpctl: has("wpctl"),
        udiskie: has("udiskie"),
        wifi: any("/sys/class/net", "wireless"),
        other_net: active(&["iwd", "systemd-networkd", "dhcpcd", "connman"]),
        nm: has("nmcli") && active(&["NetworkManager"]),
        bt: any("/sys/class/bluetooth", ""),
        bt_on: has("bluetoothctl") && active(&["bluetooth"]),
    }
}

const BTN: (f32, f32) = (90.0, 28.0); // the "fix it" button
const GO: (f32, f32) = (120.0, 34.0); // the "let's go" button
const PAD: f32 = 30.0;
const TOP: f32 = 96.0; // where the list starts, under the title
const FOOT: f32 = 78.0; // the strip with "let's go"
const CARD_W: f32 = 760.0;

pub struct Welcome {
    needs: Option<Vec<Need>>,        // looked up the first time the screen is drawn
    buttons: Vec<(f32, f32, usize)>, // where each "fix it" was drawn in the list, and its need
    hot: Option<usize>,              // the button under the pointer; `GO_HOT` is "let's go"
    scroll: f32,                     // only a small screen needs it
    tall: f32,                       // the list's height when last drawn
    pub done: bool,                  // the screen has had its say and should close
    title: Text,
    body: Text,
    small: Text,
}

const GO_HOT: usize = usize::MAX;

fn inside((x, y): (f32, f32), (bx, by): (f32, f32), (w, h): (f32, f32)) -> bool {
    (bx..bx + w).contains(&x) && (by..by + h).contains(&y)
}

impl Welcome {
    pub fn new() -> Welcome {
        let font = shared_font();
        Welcome {
            needs: None,
            buttons: vec![],
            hot: None,
            scroll: 0.0,
            tall: 0.0,
            done: false,
            title: Text::new(font.clone(), 24.0),
            body: Text::new(font.clone(), 15.0),
            small: Text::new(font, 13.0),
        }
    }

    /// The list: the key moves, then what is missing. Returns its full height.
    fn list(&mut self, cv: &mut Canvas) -> f32 {
        let p = palette();
        let scroll = self.scroll;
        let mut y = 24.0 - scroll;
        // the words beside the keys, or under them on a narrow card
        let beside = cv.w >= 640;
        for (keys, what) in STEPS {
            self.body.draw(cv, 8.0, y, keys, rgba(p.star, 1.0));
            if !beside {
                y += 22.0;
            }
            self.body.draw(cv, if beside { 250.0 } else { 8.0 }, y, what, rgba(p.text, 0.9));
            y += 34.0;
        }
        self.buttons.clear();
        let needs = self.needs.get_or_insert_with(|| missing(&look()));
        if !needs.is_empty() {
            y += 16.0;
            self.title.draw(cv, 8.0, y, "missing on this computer", rgba(p.text, 1.0));
            y += 34.0;
        }
        for (i, need) in needs.iter().enumerate() {
            self.body.draw(cv, 8.0, y, need.what, rgba(p.star, 1.0));
            if need.button {
                let x = cv.w as f32 - BTN.0 - 8.0;
                kit::pill_button(cv, &mut self.small, (x, y - 19.0, BTN.0, BTN.1), "fix it", self.hot == Some(i));
                self.buttons.push((x, y - 19.0 + scroll, i));
            }
            y += 24.0;
            for line in need.run {
                self.small.draw(cv, 8.0, y, line, rgba(p.text, 0.75));
                y += 20.0;
            }
            y += 18.0;
        }
        y + scroll
    }

    /// The card's top left corner and size: as tall as the list, as far as the screen allows.
    fn card(&self, w: f32, h: f32) -> ((f32, f32), (f32, f32)) {
        let cw = CARD_W.min(w - 40.0);
        let ch = (TOP + self.tall + FOOT).min(h - 40.0);
        ((((w - cw) / 2.0).round(), ((h - ch) / 2.0).round()), (cw, ch))
    }

    pub fn render(&mut self, w: usize, h: usize, e: f32) -> Canvas {
        let p = palette();
        if self.tall == 0.0 {
            self.tall = self.list(&mut Canvas { w: CARD_W as usize, h: 0, px: vec![] });
        }
        let ((ox, oy), (cw, ch)) = self.card(w as f32, h as f32);
        let mut cv = kit::window_plate(w, h, (ox, oy), (cw, ch), FOOT);
        self.title.draw(&mut cv, ox + PAD, oy + 46.0, "welcome to seiza", rgba(p.text, 1.0));
        self.small.draw(&mut cv, ox + PAD, oy + 70.0, "a few moves to get around", rgba(p.text, 0.55));
        let (bw, bh) = ((cw - 2.0 * PAD) as usize, (ch - TOP - FOOT) as usize);
        self.scroll = self.scroll.clamp(0.0, (self.tall - bh as f32).max(0.0));
        let mut body = Canvas { w: bw, h: bh, px: vec![0; bw * bh] };
        self.tall = self.list(&mut body);
        cv.over(&body, (ox + PAD) as i32, (oy + TOP) as i32);
        kit::pill_button(&mut cv, &mut self.body, (ox + (cw - GO.0) / 2.0, oy + ch - 52.0, GO.0, GO.1), "let's go", self.hot == Some(GO_HOT));
        kit::appear(&cv, e, (oy as usize).saturating_sub(24)..(oy + ch) as usize + 24)
    }

    /// The pointer at a screen point. True if the screen needs drawing again.
    pub fn pointer(&mut self, x: f32, y: f32, press: bool, w: f32, h: f32) -> bool {
        let ((ox, oy), (cw, ch)) = self.card(w, h);
        // a "fix it" scrolled out of the list cannot be clicked
        let (lx, ly) = (x - ox - PAD, y - oy - TOP);
        let fix = (0.0..ch - TOP - FOOT).contains(&ly).then(|| self.buttons.iter().find(|(bx, by, _)| inside((lx, ly + self.scroll), (*bx, *by), BTN))).flatten().map(|b| b.2);
        let hit = fix.or_else(|| inside((x, y), (ox + (cw - GO.0) / 2.0, oy + ch - 52.0), GO).then_some(GO_HOT));
        if press && hit == Some(GO_HOT) {
            self.done = true;
            return true;
        }
        if press
            && let Some(need) = fix.and_then(|i| self.needs.as_ref()?.get(i))
        {
            // the terminal shows the command, asks for the password and stays until Enter
            let script = format!("set -x; {}; set +x; echo; echo 'Press Enter to close.'; read -r _", need.run.join(" && "));
            self.done = Command::new("kitty").args(["sh", "-c", &script]).spawn().is_ok();
            return self.done;
        }
        std::mem::replace(&mut self.hot, hit) != hit
    }

    pub fn scroll_by(&mut self, steps: i32) {
        self.scroll += steps as f32 * 34.0; // render clamps it
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_missing_is_listed() {
        let fine = Facts { pacman: true, kitty: true, wpctl: true, udiskie: true, wifi: true, other_net: false, nm: true, bt: true, bt_on: true };
        assert!(missing(&fine).is_empty());
        assert!(missing(&Facts { nm: false, other_net: true, ..fine }).is_empty(), "iwd is left alone");
        assert!(missing(&Facts { nm: false, wifi: false, bt_on: false, bt: false, ..fine }).is_empty(), "no hardware, no nagging");
        let bare = Facts { kitty: false, wpctl: false, nm: false, bt_on: false, ..fine };
        let needs = missing(&bare);
        assert_eq!(needs.len(), 4);
        assert!(needs.iter().all(|n| !n.button), "no terminal to open");
        assert!(missing(&Facts { pacman: false, ..bare }).is_empty());
    }

    #[test]
    fn the_buttons_are_where_they_were_drawn_even_scrolled() {
        let mut screen = Welcome::new();
        screen.needs = Some(vec![Need { what: "x", run: &["true"], button: true }]);
        screen.scroll = 1000.0; // as far down as a short screen goes
        screen.render(1000, 400, 1.0);
        let ((ox, oy), (cw, ch)) = screen.card(1000.0, 400.0);
        let (x, y, _) = screen.buttons[0];
        assert!(screen.pointer(ox + PAD + x + 5.0, oy + TOP + y - screen.scroll + 5.0, false, 1000.0, 400.0));
        assert_eq!(screen.hot, Some(0));
        assert!(!screen.done);
        assert!(screen.pointer(ox + cw / 2.0, oy + ch - 35.0, true, 1000.0, 400.0), "let's go");
        assert!(screen.done);
    }
}
