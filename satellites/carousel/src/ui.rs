//! The constellation view: a window like the settings one, with a card for each constellation and one
//! to make a new one. No Wayland here, so the tests and `--dump` can run it.

use seiza_common::{
    constellation::Constellation,
    draw::{shared_font, Canvas, Rgba, Text},
    kit,
    palette::{palette, rgba},
};

const PAD: f32 = 28.0; // window edge to cards
const TOP: f32 = 72.0; // room for the title
const FOOT: f32 = 44.0; // room for what the keys do
const GAP: f32 = 16.0;
const CARD: (f32, f32) = (460.0, 360.0); // a card, when the screen has room
const STAR_REACH: f32 = 16.0; // how near a click must be to a star, in pixels

pub enum Effect {
    None,
    /// Go into a star of a constellation (loading the constellation first if it is not the open one).
    Open { name: String, star: usize },
    /// Make a new constellation with this name, and go into it.
    Create(String),
}

pub struct Ui {
    pub cards: Vec<Constellation>,
    pub current: String,      // the open constellation
    pub current_star: String, // the star you are in
    pub sel: usize,           // the picked card; `cards.len()` is the "new" card
    pub name: String,         // being typed on the new card
    pub msg: String,
    drawn: Option<(Key, Canvas)>, // the window at full visibility, redrawn only when what it shows changes
    t22: Text,
    t15: Text,
    t17: Text,
    t13: Text,
}

type Rect = (f32, f32, f32, f32);
/// Everything that can change what the window shows: screen width and height, the pick, the typed name, the message.
type Key = (usize, usize, usize, String, String);

/// The window and every card in it, on a `w` x `h` screen.
// shortcut: every card is on screen at once and they shrink to fit; scroll once there are dozens.
fn layout(n: usize, w: f32, h: f32) -> (Rect, Vec<Rect>) {
    let cols = columns(n);
    let rows = n.div_ceil(cols);
    let (cf, rf) = (cols as f32, rows as f32);
    let cw = CARD.0.min((w - 80.0 - 2.0 * PAD - (cf - 1.0) * GAP) / cf);
    let ch = CARD.1.min((h - 120.0 - TOP - FOOT - (rf - 1.0) * GAP) / rf);
    let (ww, wh) = (2.0 * PAD + cf * cw + (cf - 1.0) * GAP, TOP + rf * ch + (rf - 1.0) * GAP + FOOT);
    let (ox, oy) = (((w - ww) / 2.0).round(), ((h - wh) / 2.0).round());
    let cards = (0..n).map(|i| (ox + PAD + (i % cols) as f32 * (cw + GAP), oy + TOP + (i / cols) as f32 * (ch + GAP), cw, ch)).collect();
    ((ox, oy, ww, wh), cards)
}

fn columns(n: usize) -> usize {
    ((n as f32).sqrt().ceil() as usize).max(3).min(n.max(1))
}

/// An inked thread: a gentle arc drawn twice, a little wobbly.
fn thread(cv: &mut Canvas, a: (f32, f32), b: (f32, f32), seed: usize, c: Rgba) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy).max(1.0);
    let bend = len * (0.06 + (seed % 4) as f32 * 0.015) * if seed.is_multiple_of(2) { 1.0 } else { -1.0 };
    let ctrl = ((a.0 + b.0) / 2.0 - dy / len * bend, (a.1 + b.1) / 2.0 + dx / len * bend);
    for pass in 0..2 {
        let steps = (len / 1.6).ceil() as i32;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let (u, v) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t));
            let wob = if pass == 0 { 0.0 } else { 1.6 * (t * 9.0 + seed as f32).sin() + 1.3 };
            let (x, y) = (u * a.0 + v * ctrl.0 + t * t * b.0 - dy / len * wob, u * a.1 + v * ctrl.1 + t * t * b.1 + dx / len * wob);
            cv.round_rect(x - 0.9, y - 0.9, 1.8, 1.8, 0.9, [c[0], c[1], c[2], c[3] * if pass == 0 { 1.0 } else { 0.4 }]);
        }
    }
}

/// Where the stars of a constellation are inside its card (card-local pixels), fitted with a margin.
fn star_points(c: &Constellation, cw: f32, ch: f32) -> Vec<(f32, f32)> {
    let (x0, x1) = c.stars.iter().fold((f64::MAX, f64::MIN), |a, s| (a.0.min(s.1), a.1.max(s.1)));
    let (y0, y1) = c.stars.iter().fold((f64::MAX, f64::MIN), |a, s| (a.0.min(s.2), a.1.max(s.2)));
    let (bw, bh) = ((x1 - x0) as f32, (y1 - y0) as f32); // a single star has no width or height: it sits in the middle
    let (iw, ih) = (cw * 0.72, (ch - kit::CARD_HEAD) * 0.58);
    let s = (iw / bw.max(1.0)).min(ih / bh.max(1.0));
    let (ox, oy) = ((cw - bw * s) / 2.0, kit::CARD_HEAD + (ch - kit::CARD_HEAD - bh * s) / 2.0 - 6.0);
    c.stars.iter().map(|st| (ox + (st.1 - x0) as f32 * s, oy + (st.2 - y0) as f32 * s)).collect()
}

impl Ui {
    pub fn new(mut cards: Vec<Constellation>, current: String, current_star: String) -> Ui {
        cards.sort_by(|a, b| a.name.cmp(&b.name));
        let sel = cards.iter().position(|c| c.name == current).unwrap_or(0);
        let font = shared_font();
        Ui {
            cards,
            current,
            current_star,
            sel,
            name: String::new(),
            msg: String::new(),
            drawn: None,
            t22: Text::new(font.clone(), 22.0),
            t15: Text::new(font.clone(), 15.0),
            t17: Text::new(font.clone(), 17.0),
            t13: Text::new(font, 13.0),
        }
    }

    pub fn len(&self) -> usize {
        self.cards.len() + 1 // the new card
    }

    fn add_card(&self) -> usize {
        self.cards.len()
    }

    pub fn select(&mut self, i: usize) {
        let i = i.min(self.len() - 1);
        if i != self.sel {
            self.sel = i;
            self.msg.clear();
        }
    }

    pub fn step(&mut self, d: i32) {
        self.select((self.sel as i32 + d).clamp(0, self.len() as i32 - 1) as usize);
    }

    /// Up or down a row of the grid.
    pub fn step_row(&mut self, d: i32) {
        self.step(d * columns(self.len()) as i32);
    }

    pub fn type_text(&mut self, s: &str) {
        if self.sel == self.add_card() {
            self.name.extend(s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').take(31usize.saturating_sub(self.name.len())));
        }
    }

    pub fn backspace(&mut self) {
        self.name.pop();
    }

    /// A click at a screen point.
    pub fn click(&mut self, x: f32, y: f32, w: f32, h: f32) -> Effect {
        let (_, rects) = layout(self.len(), w, h);
        let Some(i) = rects.iter().position(|r| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3) else { return Effect::None };
        if let Some(c) = self.cards.get(i) {
            let r = rects[i];
            if let Some(star) = star_points(c, r.2, r.3).iter().position(|&(sx, sy)| (r.0 + sx - x).hypot(r.1 + sy - y) <= STAR_REACH) {
                return Effect::Open { name: c.name.clone(), star };
            }
        }
        if i == self.sel {
            return self.activate();
        }
        self.select(i);
        Effect::None
    }

    /// Enter: open the picked card, or make the new constellation.
    pub fn activate(&mut self) -> Effect {
        if self.sel == self.add_card() {
            if self.name.is_empty() {
                self.msg = "type a name for it first..".into();
                return Effect::None;
            }
            return Effect::Create(self.name.clone());
        }
        let c = &self.cards[self.sel];
        let star = if c.name == self.current { c.stars.iter().position(|s| s.0 == self.current_star).unwrap_or(0) } else { 0 };
        Effect::Open { name: c.name.clone(), star }
    }

    /// One frame at visibility `e` (0 = gone, 1 = open).
    pub fn render(&mut self, w: usize, h: usize, e: f32) -> Canvas {
        let key = (w, h, self.sel, self.name.clone(), self.msg.clone());
        if self.drawn.as_ref().is_none_or(|d| d.0 != key) {
            let content = self.draw(w, h);
            self.drawn = Some((key, content));
        }
        let ((_, oy, _, wh), _) = layout(self.len(), w as f32, h as f32);
        kit::appear(&self.drawn.as_ref().expect("drawn above").1, e, (oy as usize).saturating_sub(24)..(oy + wh) as usize + 24)
    }

    fn draw(&mut self, w: usize, h: usize) -> Canvas {
        let p = palette();
        let ((ox, oy, ww, wh), rects) = layout(self.len(), w as f32, h as f32);
        let mut cv = kit::window_plate(w, h, (ox, oy), (ww, wh), FOOT);
        self.t22.draw(&mut cv, ox + PAD, oy + 46.0, "constellations", rgba(p.text, 0.95));
        for (i, &(x, y, cw, ch)) in rects.iter().enumerate() {
            if i == self.sel {
                cv.round_rect(x - 2.0, y - 2.0, cw + 4.0, ch + 4.0, kit::CARD_R + 2.0, rgba(p.star, 0.9));
            }
            let Some(c) = self.cards.get(i) else {
                kit::card(&mut cv, &mut self.t13, x, y, cw, ch, "add custom?");
                let mid = y + kit::CARD_HEAD + (ch - kit::CARD_HEAD) / 2.0;
                cv.sparkle(x + cw / 2.0, mid - 22.0, 16.0, rgba(p.star, if i == self.sel { 1.0 } else { 0.6 }));
                let (shown, a) = if self.name.is_empty() { ("a name..", 0.4) } else { (self.name.as_str(), 0.95) };
                let fw = cw * 0.72;
                let (fx, fy) = (x + (cw - fw) / 2.0, mid + 14.0);
                cv.round_rect(fx, fy, fw, 34.0, 17.0, rgba(p.text, 0.12));
                cv.round_rect(fx + 1.0, fy + 1.0, fw - 2.0, 32.0, 16.0, rgba(p.sky, 1.0));
                let end = self.t15.draw(&mut cv, fx + 18.0, fy + 22.0, shown, rgba(p.text, a));
                if i == self.sel && !self.name.is_empty() {
                    cv.round_rect(end + 1.0, fy + 9.0, 1.5, 16.0, 0.0, rgba(p.star, 0.9));
                }
                continue;
            };
            let open = c.name == self.current;
            kit::card(&mut cv, &mut self.t13, x, y, cw, ch, "");
            self.t17.draw(&mut cv, x + 18.0, y + 27.0, &c.name, rgba(p.text, 0.95));
            if open {
                let note = "you are here";
                let nw = self.t13.width(note);
                self.t13.draw(&mut cv, x + cw - 18.0 - nw, y + 26.0, note, rgba(p.star, 0.9));
            }
            let pts: Vec<(f32, f32)> = star_points(c, cw, ch).iter().map(|&(sx, sy)| (x + sx, y + sy)).collect();
            for (k, &(a, b)) in c.links.iter().enumerate() {
                thread(&mut cv, pts[a], pts[b], k, rgba(p.star, 0.7));
            }
            for (st, &(sx, sy)) in c.stars.iter().zip(&pts) {
                let here = open && st.0 == self.current_star;
                let col = if here { p.ice } else { p.star };
                let r = if here { 10.0 } else { 7.0 };
                cv.round_rect(sx - r * 1.5, sy - r * 1.5, r * 3.0, r * 3.0, r * 1.5, rgba(col, 0.10));
                cv.sparkle(sx, sy, r, rgba(col, 1.0));
                let label: String = st.0.chars().take(16).collect();
                let lw = self.t13.width(&label);
                self.t13.draw(&mut cv, sx - lw / 2.0, sy + 23.0, &label, rgba(p.text, if here { 0.9 } else { 0.5 }));
            }
        }
        let hint = if self.sel == self.add_card() { "type a name  -  enter to make it  -  arrows to look around  -  esc to close" } else { "arrows to look around  -  enter or click a star to go there  -  esc to close" };
        let text = if self.msg.is_empty() { hint } else { &self.msg };
        let tw = self.t13.width(text);
        self.t13.draw(&mut cv, ox + (ww - tw) / 2.0, oy + wh - 14.0, text, rgba(p.text, 0.45));
        cv
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn con(name: &str, stars: &[(&str, f64, f64)], links: &[(usize, usize)]) -> Constellation {
        Constellation { name: name.into(), stars: stars.iter().map(|s| (s.0.to_string(), s.1, s.2)).collect(), links: links.to_vec() }
    }

    fn ui() -> Ui {
        Ui::new(
            vec![con("work", &[("a", 960.0, 540.0), ("b", 3360.0, 540.0), ("c", 3360.0, 2040.0)], &[(0, 1), (1, 2)]), con("chill", &[("x", 960.0, 540.0)], &[])],
            "work".into(),
            "b".into(),
        )
    }

    #[test]
    fn it_opens_on_the_constellation_you_are_in_and_cards_are_a_to_z() {
        let u = ui();
        assert_eq!(u.cards.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["chill", "work"]);
        assert_eq!(u.sel, 1);
        assert_eq!(u.len(), 3, "the add card is one more");
    }

    #[test]
    fn a_single_star_sits_in_the_middle_of_its_card() {
        let u = ui();
        let pts = star_points(&u.cards[0], 340.0, 250.0); // "chill" has one star
        assert!((pts[0].0 - 170.0).abs() < 1.0 && (pts[0].1 - 140.0).abs() < 10.0, "{pts:?}"); // under the title
    }

    #[test]
    fn the_arrows_stop_at_the_ends() {
        let mut u = ui();
        u.step(5);
        assert_eq!(u.sel, 2);
        u.step(-9);
        assert_eq!(u.sel, 0);
    }

    #[test]
    fn enter_opens_the_star_you_are_in_or_the_first_of_another() {
        let mut u = ui();
        assert!(matches!(u.activate(), Effect::Open { ref name, star: 1 } if name == "work"), "you are in star b of work");
        u.select(0);
        assert!(matches!(u.activate(), Effect::Open { ref name, star: 0 } if name == "chill"));
    }

    #[test]
    fn the_add_card_needs_a_name_made_of_safe_characters() {
        let mut u = ui();
        u.select(2);
        assert!(matches!(u.activate(), Effect::None) && u.msg.contains("name"));
        u.type_text("my sky!");
        assert_eq!(u.name, "mysky");
        assert!(matches!(u.activate(), Effect::Create(ref n) if n == "mysky"));
        u.select(0);
        u.type_text("zzz"); // typing only goes to the add card
        assert_eq!(u.name, "mysky");
    }

    #[test]
    fn a_click_on_a_star_opens_it_and_a_click_on_a_card_picks_then_opens_it() {
        let mut u = ui();
        let (w, h) = (1920.0, 1080.0);
        let (_, rects) = layout(u.len(), w, h);
        let work = rects[1];
        let pts = star_points(&u.cards[1], work.2, work.3);
        assert!(matches!(u.click(work.0 + pts[2].0, work.1 + pts[2].1, w, h), Effect::Open { star: 2, .. }));
        let chill = (rects[0].0 + 5.0, rects[0].1 + 5.0);
        assert!(matches!(u.click(chill.0, chill.1, w, h), Effect::None));
        assert_eq!(u.sel, 0);
        assert!(matches!(u.click(chill.0, chill.1, w, h), Effect::Open { ref name, .. } if name == "chill"));
    }

    #[test]
    fn many_constellations_still_fit_the_screen() {
        for n in 1..40 {
            let (win, cards) = layout(n, 1280.0, 720.0);
            assert_eq!(cards.len(), n);
            assert!(win.0 >= 0.0 && win.1 >= 0.0 && cards.iter().all(|c| c.2 > 0.0 && c.3 > 0.0 && c.0 + c.2 <= 1280.0 && c.1 + c.3 <= 720.0), "{n}");
        }
    }

    #[test]
    fn it_draws_open_and_faded_out_without_trouble() {
        let mut u = ui();
        let open = u.render(1280, 720, 1.0);
        u.step(1);
        assert_ne!(open.px, u.render(1280, 720, 1.0).px, "the pick shows");
        assert!(u.render(1280, 720, 0.0).px.iter().all(|p| p >> 24 == 0), "fully faded out is fully clear");
    }
}

#[cfg(test)]
mod timing {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore]
    fn how_long_a_frame_takes() {
        let con = |n: &str, k: usize| Constellation { name: n.into(), stars: (0..k).map(|i| (format!("s{i}"), 960.0 + 2400.0 * (i % 4) as f64, 540.0 + 1500.0 * (i / 4) as f64)).collect(), links: (1..k).map(|i| (i - 1, i)).collect() };
        let mut u = Ui::new(vec![con("a", 7), con("b", 6), con("c", 5)], "a".into(), "s1".into());
        u.render(1920, 1080, 1.0);
        let t = Instant::now();
        for k in 0..20 { u.render(1920, 1080, 0.3 + k as f32 * 0.03); }
        println!("while opening: {:?} per frame", t.elapsed() / 20);
    }
}
