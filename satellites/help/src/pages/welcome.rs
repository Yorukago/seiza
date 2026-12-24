//! The first page a new user meets: the handful of moves that make the rest findable. Seiza opens it once, on the
//! first start (`seiza-help --welcome`).

use std::process::Command;

use seiza_common::draw::Canvas;
use seiza_common::kit;
use seiza_common::palette::{palette, rgba};

use super::{Fonts, Page};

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
        wifi: any("/sys/class/net", "wireless"),
        other_net: active(&["iwd", "systemd-networkd", "dhcpcd", "connman"]),
        nm: has("nmcli") && active(&["NetworkManager"]),
        bt: any("/sys/class/bluetooth", ""),
        bt_on: has("bluetoothctl") && active(&["bluetooth"]),
    }
}

/// The "fix it" button's size.
const BTN: (f32, f32) = (90.0, 28.0);

#[derive(Default)]
pub struct Welcome {
    needs: Option<Vec<Need>>,        // looked up the first time the page is drawn
    buttons: Vec<(f32, f32, usize)>, // where each button was drawn, and its need
    hot: Option<usize>,
    done: bool,
}

impl Page for Welcome {
    fn name(&self) -> &'static str {
        "welcome"
    }

    fn blurb(&self) -> String {
        "a few moves to get around \u{2022} Esc closes this".into()
    }

    fn draw(&mut self, cv: &mut Canvas, f: &mut Fonts, scroll: f32) -> f32 {
        let p = palette();
        let mut y = 24.0 - scroll;
        // the words beside the keys, or under them on a narrow card
        let beside = cv.w >= 640;
        for (keys, what) in STEPS {
            f.body.draw(cv, 8.0, y, keys, rgba(p.star, 1.0));
            if !beside {
                y += 22.0;
            }
            f.body.draw(cv, if beside { 250.0 } else { 8.0 }, y, what, rgba(p.text, 0.9));
            y += 34.0;
        }
        self.buttons.clear();
        let needs = self.needs.get_or_insert_with(|| missing(&look()));
        if !needs.is_empty() {
            y += 16.0;
            f.title.draw(cv, 8.0, y, "missing on this computer", rgba(p.text, 1.0));
            y += 34.0;
        }
        for (i, need) in needs.iter().enumerate() {
            f.body.draw(cv, 8.0, y, need.what, rgba(p.star, 1.0));
            if need.button {
                let x = (cv.w as f32 - BTN.0 - 8.0).min(550.0);
                kit::pill_button(cv, f.small, (x, y - 19.0, BTN.0, BTN.1), "fix it", self.hot == Some(i));
                self.buttons.push((x, y - 19.0 + scroll, i));
            }
            y += 24.0;
            for line in need.run {
                f.small.draw(cv, 8.0, y, line, rgba(p.text, 0.75));
                y += 20.0;
            }
            y += 18.0;
        }
        y + scroll
    }

    fn pointer(&mut self, x: f32, y: f32, press: bool) -> bool {
        let hit = self.buttons.iter().find(|(bx, by, _)| (*bx..bx + BTN.0).contains(&x) && (*by..by + BTN.1).contains(&y)).map(|b| b.2);
        if press
            && let Some(need) = hit.and_then(|i| self.needs.as_ref()?.get(i))
        {
            // the terminal shows the command, asks for the password and stays until Enter
            let script = format!("set -x; {}; set +x; echo; echo 'Press Enter to close.'; read -r _", need.run.join(" && "));
            self.done = Command::new("kitty").args(["sh", "-c", &script]).spawn().is_ok();
            return self.done;
        }
        std::mem::replace(&mut self.hot, hit) != hit
    }

    fn done(&self) -> bool {
        self.done
    }

    fn rows(&self) -> Vec<(String, String)> {
        STEPS.iter().map(|(k, w)| (k.to_string(), w.to_string())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_missing_is_listed() {
        let fine = Facts { pacman: true, kitty: true, wpctl: true, wifi: true, other_net: false, nm: true, bt: true, bt_on: true };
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
    fn a_button_lights_up_where_it_was_drawn_even_scrolled() {
        let font = seiza_common::draw::shared_font();
        let text = |px| seiza_common::draw::Text::new(font.clone(), px);
        let (mut title, mut body, mut small) = (text(24.0), text(15.0), text(13.0));
        let mut fonts = Fonts { title: &mut title, body: &mut body, small: &mut small };
        let mut page = Welcome { needs: Some(vec![Need { what: "x", run: &["true"], button: true }]), ..Default::default() };
        page.draw(&mut Canvas { w: 1000, h: 500, px: vec![0; 1000 * 500] }, &mut fonts, 86.0);
        let (x, y, _) = page.buttons[0];
        assert!(page.pointer(x + 5.0, y + 5.0, false));
        assert_eq!(page.hot, Some(0));
        assert!(page.pointer(2.0, 2.0, false));
        assert!(!page.done());
    }
}
