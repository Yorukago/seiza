//! The password prompt's drawing: a small card in the middle of the screen. No Wayland here, so
//! `--dump` can render it.

use seiza_common::{
    draw::{shared_font, Canvas, Text},
    kit,
    palette::{palette, rgba},
};

pub const CW: f32 = 480.0;
const PAD: f32 = 32.0;
const FIELD_H: f32 = 40.0;
const MAX_STARS: usize = 22; // as many as the field holds

pub struct Ui {
    t22: Text,
    t15: Text,
    t13: Text,
    pub message: String,
    pub user: String,
    pub typed: usize,
    pub wrong: bool, // the last password did not work
    pub checking: bool, // a password was sent and polkit has not answered yet
    back: Option<(usize, usize, usize, Canvas)>, // the plate, and the size it was drawn for
}

/// Where the card and its parts are on a `w` x `h` screen.
pub struct Layout {
    pub card: (f32, f32, f32, f32),
    pub field: (f32, f32, f32, f32),
    pub cancel: (f32, f32, f32, f32),
    pub allow: (f32, f32, f32, f32),
    pub lines: Vec<String>,
}

impl Ui {
    pub fn new(message: &str, user: &str, wrong: bool) -> Ui {
        let font = shared_font();
        Ui { t22: Text::new(font.clone(), 22.0), t15: Text::new(font.clone(), 15.0), t13: Text::new(font, 13.0), message: message.into(), user: user.into(), typed: 0, wrong, checking: false, back: None }
    }

    pub fn layout(&mut self, w: usize, h: usize) -> Layout {
        let lines = kit::wrap(&mut self.t15, &self.message, CW - 2.0 * PAD);
        let ch = 150.0 + 21.0 * lines.len() as f32 + FIELD_H + 56.0;
        let (ox, oy) = ((w as f32 - CW) / 2.0, (h as f32 - ch) / 2.0);
        let field_y = oy + 108.0 + 21.0 * lines.len() as f32;
        let by = oy + ch - 54.0;
        Layout {
            card: (ox, oy, CW, ch),
            field: (ox + PAD, field_y, CW - 2.0 * PAD, FIELD_H),
            cancel: (ox + CW - PAD - 200.0, by, 90.0, 32.0),
            allow: (ox + CW - PAD - 100.0, by, 100.0, 32.0),
            lines,
        }
    }

    /// The frame at visibility `e` (0 = gone, 1 = there). `hover` is 1 over cancel, 2 over allow.
    pub fn render(&mut self, w: usize, h: usize, e: f32, hover: u8) -> Canvas {
        let p = palette();
        let lay = self.layout(w, h);
        let (ox, oy, cw, ch) = lay.card;
        if self.back.as_ref().is_none_or(|b| (b.0, b.1, b.2) != (w, h, ch as usize)) {
            self.back = Some((w, h, ch as usize, kit::window_plate(w, h, (ox, oy), (cw, ch), 0.0)));
        }
        let mut cv = self.back.as_ref().expect("made above").3.clone();
        self.t22.draw(&mut cv, ox + PAD, oy + 58.0, "who goes there?", rgba(p.text, 1.0));
        for (i, l) in lay.lines.iter().enumerate() {
            self.t15.draw(&mut cv, ox + PAD, oy + 90.0 + 21.0 * i as f32, l, rgba(p.text, 0.75));
        }
        let (fx, fy, fw, fh) = lay.field;
        cv.round_rect(fx, fy, fw, fh, fh / 2.0, rgba(if self.wrong && !self.checking { p.star } else { p.text }, if self.wrong && !self.checking { 0.7 } else { 0.14 }));
        cv.round_rect(fx + 1.0, fy + 1.0, fw - 2.0, fh - 2.0, fh / 2.0 - 1.0, rgba(p.sky, 1.0));
        if self.typed == 0 {
            self.t15.draw(&mut cv, fx + 20.0, fy + fh / 2.0 + 5.0, &format!("password for {}", self.user), rgba(p.text, 0.35));
        }
        for i in 0..self.typed.min(MAX_STARS) { // each typed letter is a star
            cv.sparkle(fx + 26.0 + 17.0 * i as f32, fy + fh / 2.0, 5.0, rgba(p.star, 0.95));
        }
        let note = if self.checking { "checking..." } else if self.wrong { "wrong password, try again" } else { "enter to allow" };
        let lit = self.wrong && !self.checking;
        self.t13.draw(&mut cv, ox + PAD, lay.cancel.1 + 20.0, note, rgba(if lit { p.star } else { p.text }, if lit { 0.9 } else if self.checking { 0.7 } else { 0.4 }));
        kit::pill_button(&mut cv, &mut self.t13, lay.cancel, "cancel", hover == 1);
        kit::pill_button(&mut cv, &mut self.t13, lay.allow, "allow", hover == 2);
        kit::appear(&cv, e, (oy as usize).saturating_sub(24)..(oy + ch) as usize + 24)
    }
}
