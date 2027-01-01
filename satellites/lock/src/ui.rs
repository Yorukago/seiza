//! The lock screen's drawing: a night sky with a moon, the clock, and the
//! password as sky stars waking up. No Wayland here, so `--dump` can render it.

use std::time::Instant;

use seiza_common::{
    draw::{blend, fit, shared_font, Canvas, Rgba, Text},
    local_time, moon_age, moon_name, nowline, Outfit,
    palette::{LOW_RED, palette, rgba},
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Idle,
    Checking,
    Wrong,
}

pub struct Ui {
    big: Text,
    small: Text,
    sky: Option<Canvas>,              // the sky for the current size; it never changes while locked
    base: Option<(String, Canvas)>,   // sky + clock + quip, and what it was drawn for
    start: Instant,
    lit: Vec<(usize, f32)>,          // one woken sky star per typed character: which, and when
    dying: Vec<(usize, f32, f32)>,    // stars going back to sleep: which, since when, for how long
    seed: u64,                        // picks the stars; never anything derived from what is typed
    picks: u64,
    prev_status: Status,
    busy: bool,
    pokes: u32,  // clicks on the moon since it locked
    poked: f32,  // when the last one landed, seconds since start
    magic: bool, // a full or new moon: the only nights it answers
    moon_cache: Option<(String, Canvas)>,
    outfit: Option<Outfit>,
    lines: bool, // Yoru's lines (the words under the password): `lines` in ~/.config/seiza/yoru
    fast: bool,                       // something quick is moving (a pop, a shake): worth every frame the screen has
    battery: Option<(u32, bool)>,     // percent and charging, re-read every half minute; None on a desktop
    battery_read: Option<Instant>,
    lyrics: Option<[String; 3]>,      // before, now, after, from seiza-wonder; read on every `key`
}

fn hash(n: u64) -> u64 {
    let mut h = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD6E8_FEB8_6659_FD93;
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^ (h >> 32)
}

fn unit(h: u64, shift: u32) -> f32 {
    ((h >> shift) & 0xFFFF) as f32 / 65535.0
}

const POKES: u32 = 5; // clicks on the moon before it shows a face
const FACES: [&str; 3] = [":3", ">w<", "ouo"];

/// Where the moon is on a `w` x `h` screen: centre and radius.
fn moon(w: f32, h: f32) -> (f32, f32, f32) {
    (w / 2.0, h * 0.27, h * 0.11)
}

/// The season's outfit, drawn over the moon. `face` is whether it is awake, which moves the shades out of the way.
fn wear(cv: &mut Canvas, cx: f32, my: f32, r: f32, outfit: Outfit, face: bool) {
    let white = rgba([0.97, 0.97, 1.0], 1.0);
    let disc = |cv: &mut Canvas, x: f32, y: f32, rad: f32, c: Rgba| cv.shape(x, y, rad, c, |px, py| (px - x).hypot(py - y) <= rad);
    let (bx, by) = (cx - r * 0.34, my - r * 0.84); // where a hat's brim sits
    let (sin, cos) = (-0.38f32).sin_cos();
    let at = move |u: f32, v: f32| (bx + u * cos - v * sin, by + u * sin + v * cos); // u along the brim, v down
    let local = move |x: f32, y: f32| ((x - bx) * cos + (y - by) * sin, (y - by) * cos - (x - bx) * sin);
    let brim = |cv: &mut Canvas, half: f32, thick: f32, c: Rgba| {
        cv.shape(bx, by, half + thick, c, move |x, y| {
            let (u, v) = local(x, y);
            (u - u.clamp(-half, half)).hypot(v) <= thick
        });
    };
    let cone = |cv: &mut Canvas, tall: f32, wide: f32, flop: f32, c: Rgba| {
        cv.shape(bx, by, r * 1.3, c, move |x, y| {
            let (u, v) = local(x, y);
            let up = -v / tall; // 0 at the brim, 1 at the tip
            (0.0..=1.0).contains(&up) && (u + up * up * flop).abs() <= wide * (1.0 - up * 0.85)
        });
    };
    match outfit {
        Outfit::Santa => {
            cone(cv, r * 0.8, r * 0.48, r * 0.6, rgba([0.82, 0.18, 0.24], 1.0));
            brim(cv, r * 0.45, r * 0.13, white);
            let (px, py) = at(-r * 0.6, -r * 0.8);
            disc(cv, px, py, r * 0.17, white);
        }
        Outfit::Witch => {
            let purple = rgba([0.36, 0.24, 0.55], 1.0);
            cone(cv, r * 1.0, r * 0.42, r * 0.35, purple);
            cv.shape(bx, by, r, rgba([0.95, 0.70, 0.25], 1.0), move |x, y| {
                let (u, v) = local(x, y);
                let up = -v / r; // the same cone, only the strip just above the brim
                (0.0..=0.22).contains(&up) && (u + up * up * r * 0.35).abs() <= r * 0.42 * (1.0 - up * 0.85)
            });
            brim(cv, r * 0.68, r * 0.07, purple);
        }
        Outfit::Flowers => {
            for (i, deg) in [172.0f32, 197.0, 222.0, 247.0, 272.0, 295.0].iter().enumerate() {
                let (s, c) = deg.to_radians().sin_cos();
                let (x, y) = (cx + c * r * 0.98, my + s * r * 0.98);
                let petal = rgba([[1.0, 0.66, 0.78], [0.97, 0.97, 1.0], [0.74, 0.66, 0.98]][i % 3], 1.0);
                disc(cv, x + r * 0.12, y + r * 0.09, r * 0.07, rgba([0.45, 0.68, 0.42], 1.0)); // a leaf
                for p in 0..5 {
                    let (ps, pc) = ((p as f32 * 72.0 + deg).to_radians()).sin_cos();
                    disc(cv, x + pc * r * 0.085, y + ps * r * 0.085, r * 0.072, petal);
                }
                disc(cv, x, y, r * 0.055, rgba([1.0, 0.82, 0.30], 1.0));
            }
        }
        Outfit::Shades => {
            // asleep they rest on the nose's height of the crescent's lit side; awake they are pushed up on the forehead
            let (gx, gy) = if face { (cx, my - r * 0.50) } else { (cx - r * 0.40, my - r * 0.05) };
            let (lens, gap) = if face { (r * 0.24, r * 0.31) } else { (r * 0.19, r * 0.24) };
            let frame = rgba([0.95, 0.45, 0.55], 1.0);
            cv.shape(gx, gy, gap, frame, |x, y| (x - gx).abs() <= gap && (y - gy + lens * 0.25).abs() <= r * 0.025);
            for side in [-1.0f32, 1.0] {
                let lx = gx + side * gap;
                disc(cv, lx, gy, lens, frame);
                disc(cv, lx, gy, lens * 0.80, rgba([0.13, 0.12, 0.22], 1.0));
                disc(cv, lx - lens * 0.3, gy - lens * 0.3, lens * 0.16, rgba([0.75, 0.85, 1.0], 0.9)); // a glint
            }
        }
        Outfit::Scarf => {
            let (wool, stripe) = (rgba([0.80, 0.33, 0.20], 1.0), rgba([0.97, 0.78, 0.35], 1.0));
            let (tx, ty) = (cx - r * 0.45, my + r * 0.75);
            cv.shape(tx, ty + r * 0.3, r * 0.5, wool, |x, y| (0.0..=r * 0.62).contains(&(y - ty)) && (x - tx + (y - ty) * 0.25).abs() <= r * 0.15);
            cv.shape(tx, ty + r * 0.42, r * 0.5, stripe, |x, y| (r * 0.38..=r * 0.47).contains(&(y - ty)) && (x - tx + (y - ty) * 0.25).abs() <= r * 0.15);
            // the wrap follows the curve of the chin
            let wrap = |x: f32| my + r * 0.70 - (x - cx) * (x - cx) / (r * 3.0);
            cv.shape(cx, my + r * 0.6, r * 1.2, wool, |x, y| (x - cx).abs() <= r * 0.76 && (y - wrap(x)).abs() <= r * 0.13);
            cv.shape(cx, my + r * 0.6, r * 1.2, stripe, |x, y| (x - cx).abs() <= r * 0.76 && (y - wrap(x)).abs() <= r * 0.03);
        }
    }
}

/// A little face in soft brown with pink cheeks, centred on (x, y), sized for a moon of radius `r`.
fn draw_face(cv: &mut Canvas, face: &str, x: f32, y: f32, r: f32) {
    let ink = rgba([0.38, 0.26, 0.25], 1.0);
    let stroke = |cv: &mut Canvas, pts: &[(f32, f32)]| {
        let half = r * 0.035;
        for seg in pts.windows(2) {
            let (ax, ay, bx, by) = (x + seg[0].0 * r, y + seg[0].1 * r, x + seg[1].0 * r, y + seg[1].1 * r);
            let (dx, dy) = (bx - ax, by - ay);
            cv.shape((ax + bx) / 2.0, (ay + by) / 2.0, dx.hypot(dy) / 2.0 + half, ink, |px, py| {
                let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                (px - ax - dx * t).hypot(py - ay - dy * t) <= half
            });
        }
    };
    let arc = |cx: f32, cy: f32, rx: f32, ry: f32, from: f32, to: f32| -> Vec<(f32, f32)> {
        (0..=16).map(|i| (from + (to - from) * i as f32 / 16.0).to_radians()).map(|a| (cx + rx * a.cos(), cy + ry * a.sin())).collect()
    };
    for side in [-1.0f32, 1.0] {
        let (bx, by) = (x + side * 0.54 * r, y + 0.14 * r);
        cv.shape(bx, by, r * 0.16, rgba([0.95, 0.52, 0.56], 0.55), |px, py| ((px - bx) / (r * 0.15)).hypot((py - by) / (r * 0.085)) <= 1.0);
        match face {
            ">w<" => stroke(cv, &[(side * 0.46, -0.24), (side * 0.24, -0.12), (side * 0.46, 0.0)]),
            "ouo" => stroke(cv, &arc(side * 0.34, -0.12, 0.10, 0.12, 0.0, 360.0)),
            _ => {
                let (ex, ey) = (x + side * 0.34 * r, y - 0.11 * r);
                cv.shape(ex, ey, r * 0.085, ink, |px, py| (px - ex).hypot(py - ey) <= r * 0.075);
            }
        }
    }
    if face == "ouo" {
        stroke(cv, &arc(0.0, 0.10, 0.11, 0.12, 0.0, 180.0));
    } else {
        stroke(cv, &arc(-0.095, 0.11, 0.095, 0.11, 0.0, 180.0));
        stroke(cv, &arc(0.095, 0.11, 0.095, 0.11, 0.0, 180.0));
    }
}

/// The moon on a clear canvas, its centre in the middle: a crescent, or full and awake once it shows a face.
fn moon_picture(r: f32, face: Option<&str>, outfit: Option<Outfit>) -> Canvas {
    let side = (r * 4.2).ceil() as usize; // room for the tallest hat
    let mut cv = Canvas { w: side, h: side, px: vec![0; side * side] };
    let (c, ink) = (side as f32 / 2.0, rgba(palette().text, 1.0));
    match face {
        Some(face) => {
            cv.shape(c, c, r, ink, |x, y| (x - c).hypot(y - c) <= r);
            draw_face(&mut cv, face, c, c + r * 0.12, r);
        }
        None => cv.crescent(c, c, r, ink),
    }
    if let Some(outfit) = outfit {
        wear(&mut cv, c, c, r, outfit, face.is_some());
    }
    cv
}

/// How far a poked moon is swung aside `since` seconds after the click, in moon radii.
fn wiggle(since: f32) -> f32 {
    if (0.0..0.6).contains(&since) { 0.11 * (-5.0 * since).exp() * (since * 26.0).sin() } else { 0.0 }
}

/// The moon only wakes on the nights the clock widget calls full or new.
fn moon_is_magic() -> bool {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    matches!(moon_name(moon_age(now)), "full moon" | "new moon")
}

const SKY_STARS: u64 = 70;

/// Sky star `i`: position as fractions of the screen, radius in pixels, brightness.
fn sky_star(i: u64) -> (f32, f32, f32, f32) {
    let hv = hash(i + 100);
    (unit(hv, 0), unit(hv, 16), 1.5 + unit(hv, 32) * 3.5, 0.4 + unit(hv, 48) * 0.5)
}

/// Behind the moon, the clock, the words or the battery: never a star worth waking.
fn hidden(x: f32, y: f32) -> bool {
    (x > 0.3 && x < 0.7 && y > 0.15 && y < 0.92) || (x > 0.85 && y > 0.88)
}

/// The soft glow used around the moon and stars: one smooth pass, fading out over four radii.
fn glow(cv: &mut Canvas, x: f32, y: f32, r: f32, c: Rgba) {
    let reach = r * 4.0;
    let (x0, x1) = ((x - reach).max(0.0) as usize, ((x + reach) as usize + 1).min(cv.w));
    let (y0, y1) = ((y - reach).max(0.0) as usize, ((y + reach) as usize + 1).min(cv.h));
    for py in y0..y1 {
        for px in x0..x1 {
            let t = 1.0 - (px as f32 + 0.5 - x).hypot(py as f32 + 0.5 - y) / reach;
            if t > 0.0 {
                blend(&mut cv.px[py * cv.w + px], c, 0.6 * t * t);
            }
        }
    }
}

fn draw_sky(w: usize, h: usize) -> Canvas {
    let p = palette();
    let mut cv = Canvas { w, h, px: vec![0xFF00_0000 | ch(p.sky[0]) << 16 | ch(p.sky[1]) << 8 | ch(p.sky[2]); w * h] };
    let (fw, fh) = (w as f32, h as f32);
    if let Some((season, _)) = seiza_common::season() {
        seiza_common::draw::wash(&mut cv.px, w, season);
    }
    // a few big, dim clouds of dust and mist
    for i in 0..6u64 {
        let hv = hash(i + 7);
        let (x, y, r) = (unit(hv, 0) * fw, unit(hv, 16) * fh, fh * (0.18 + unit(hv, 32) * 0.2));
        glow(&mut cv, x, y, r * 0.5, rgba(if i % 2 == 0 { p.dust } else { p.mist }, 0.55));
    }
    // scattered stars, each its own size and brightness
    for i in 0..SKY_STARS {
        let (x, y, r, bright) = sky_star(i);
        let (x, y) = (x * fw, y * fh);
        glow(&mut cv, x, y, r, rgba(p.star, 0.35));
        cv.sparkle(x, y, r, rgba(p.star, bright));
    }
    // the moon's glow and the star keeping it company; the moon itself is drawn on top, see `moon_picture`
    let (cx, my, mr) = moon(fw, fh);
    glow(&mut cv, cx, my, mr, rgba(p.text, 0.5));
    cv.sparkle(cx + mr * 1.15, my - mr * 0.1, mr * 0.2, rgba(p.star, 1.0));
    cv
}

fn ch(v: f32) -> u32 {
    (v * 255.0) as u32
}

/// The battery in the bottom right corner: a small outlined pill with a battery and the percentage.
/// Gold normally, ice while charging, pink when it is nearly empty.
fn battery_pill(cv: &mut Canvas, text: &mut Text, pct: u32, charging: bool) {
    let p = palette();
    let label = format!("{pct}%");
    let (h, margin) = (40.0, 40.0);
    let w = 20.0 + 26.0 + 10.0 + text.width(&label) + 20.0;
    let (x, y) = (cv.w as f32 - margin - w, cv.h as f32 - margin - h);
    cv.round_rect(x - 1.0, y - 1.0, w + 2.0, h + 2.0, h / 2.0 + 1.0, rgba(p.star, 0.35));
    cv.round_rect(x, y, w, h, h / 2.0, rgba(p.panel, 1.0));
    let fill = if charging { p.ice } else if pct <= 20 { LOW_RED } else { p.star };
    let (bx, cy) = (x + 20.0, y + h / 2.0);
    cv.round_rect(bx, cy - 7.0, 24.0, 14.0, 3.5, rgba(p.text, 0.55)); // shell
    cv.round_rect(bx + 1.5, cy - 5.5, 21.0, 11.0, 2.5, rgba(p.panel, 1.0));
    cv.round_rect(bx + 24.0, cy - 3.0, 2.0, 6.0, 1.0, rgba(p.text, 0.55)); // nub
    cv.round_rect(bx + 2.5, cy - 4.5, 19.0 * pct.min(100) as f32 / 100.0, 9.0, 2.0, rgba(fill, 1.0));
    text.draw(cv, bx + 26.0 + 10.0, cy + 6.0, &label, rgba(p.text, 0.85));
}

/// Overshoots well past 1 before settling: a star popping up.
fn bloom(t: f32) -> f32 {
    let (c1, c3) = (3.2f32, 4.2f32);
    let t = t.clamp(0.0, 1.0) - 1.0;
    1.0 + c3 * t * t * t + c1 * t * t
}

impl Ui {
    pub fn new() -> Ui {
        let font = shared_font(); // parsed once per process
        Ui {
            big: Text::new(font.clone(), 112.0),
            small: Text::new(font, 18.0),
            sky: None,
            base: None,
            start: Instant::now(),
            lit: vec![],
            dying: vec![],
            seed: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64),
            picks: 0,
            prev_status: Status::Idle,
            busy: true,
            pokes: 0,
            poked: -1.0,
            magic: moon_is_magic(),
            moon_cache: None,
            outfit: seiza_common::season().map(|s| s.1),
            lines: seiza_common::config::flag("yoru", "lines", true),
            fast: false,
            battery: None,
            battery_read: None,
            lyrics: None,
        }
    }

    /// A click at (x, y) on a `w` x `h` screen. True if the moon felt it, and so needs drawing again.
    pub fn poke(&mut self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let (cx, my, r) = moon(w, h);
        let hit = self.magic && (x - cx).hypot(y - my) <= r;
        if hit {
            self.pokes += 1;
            self.poked = self.start.elapsed().as_secs_f32();
        }
        hit
    }

    /// For `--dump`: a full moon, whatever the date says.
    pub fn force_magic(&mut self) {
        self.magic = true;
    }

    fn face(&self) -> Option<&'static str> {
        self.pokes.checked_sub(POKES).map(|n| FACES[n as usize % FACES.len()])
    }

    /// What decides whether a redraw is needed even when nothing is animating.
    pub fn key(&mut self, typed: usize, status: Status) -> String {
        self.lyrics = nowline::read();
        format!("{}|{typed}|{status:?}|{:?}", local_time(seiza_common::clock_fmt()), self.lyrics)
    }

    /// True while something on screen is moving by itself, so the caller should keep redrawing.
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// True while that movement is quick.
    pub fn fast(&self) -> bool {
        self.fast
    }

    fn centered(t: &mut Text, cv: &mut Canvas, cx: f32, base: f32, s: &str, c: Rgba) {
        let w = t.width(s);
        t.draw(cv, cx - w / 2.0, base, s, c);
    }

    /// A sleeping visible star, or any visible one once they are all awake.
    fn pick(&mut self) -> usize {
        let visible = (0..SKY_STARS).filter(|&i| {
            let s = sky_star(i);
            !hidden(s.0, s.1)
        });
        let mut free: Vec<usize> = visible.clone().map(|i| i as usize).filter(|i| self.lit.iter().all(|l| l.0 != *i)).collect();
        if free.is_empty() {
            free = visible.map(|i| i as usize).collect();
        }
        self.picks += 1;
        free[(hash(self.seed.wrapping_add(self.picks)) % free.len() as u64) as usize]
    }

    /// Move the animation state on to now, given what is typed.
    fn advance(&mut self, typed: usize, status: Status) -> f32 {
        let now = self.start.elapsed().as_secs_f32();
        match status {
            // Enter empties the password while PAM thinks: the stars wait for the answer
            Status::Checking => {}
            Status::Wrong if self.prev_status != Status::Wrong => {
                self.dying.extend(self.lit.drain(..).map(|l| (l.0, now, 0.7)));
            }
            _ => {
                while self.lit.len() < typed {
                    let star = self.pick();
                    self.lit.push((star, now));
                }
                while self.lit.len() > typed {
                    let l = self.lit.pop().unwrap();
                    self.dying.push((l.0, now, 0.25));
                }
            }
        }
        self.dying.retain(|d| now - d.1 < d.2);
        self.prev_status = status;
        self.fast = status == Status::Checking
            || self.lit.last().is_some_and(|l| now - l.1 < 0.65)
            || !self.dying.is_empty()
            || now - self.poked < 0.65;
        self.busy = self.fast;
        now
    }

    pub fn render(&mut self, w: usize, h: usize, typed: usize, status: Status) -> Canvas {
        let now = self.advance(typed, status);
        if self.sky.as_ref().is_none_or(|s| s.w != w || s.h != h) {
            self.sky = Some(draw_sky(w, h));
        }
        let p = palette();
        let (fw, fh, cx) = (w as f32, h as f32, w as f32 / 2.0);

        // the part that changes only with the minute or the words: the clock and what Seiza says
        let quip = match status {
            // lines off in the settings, but a rejection must still be said: the stars are gone by then
            _ if !self.lines && status != Status::Wrong => "",
            Status::Idle if typed == 0 => "welcome back. i didn't touch anything..",
            Status::Idle => "take your time..",
            Status::Checking => "one sec..",
            Status::Wrong => "hm. that's not it.. try again?",
        };
        if self.battery_read.is_none_or(|t| t.elapsed().as_secs() >= 30) {
            self.battery = seiza_common::sys::read_battery();
            self.battery_read = Some(Instant::now());
        }
        // without a password box something has to say what to type, so `lines` does not switch this off
        let ask = match (status, typed, std::env::var("USER")) {
            (Status::Idle, 0, Ok(user)) => format!("so {user}.. what's the password?"),
            (Status::Idle, 0, Err(_)) => "so.. what's the password?".to_string(),
            _ => String::new(),
        };
        let key = format!("{w}x{h}|{ask}|{}|{quip}|{:?}", local_time(seiza_common::clock_fmt()), self.battery);
        if self.base.as_ref().is_none_or(|(k, _)| *k != key) {
            let mut cv = Canvas { w, h, px: self.sky.as_ref().unwrap().px.clone() };
            if let Some((pct, charging)) = self.battery {
                battery_pill(&mut cv, &mut self.small, pct, charging);
            }
            Self::centered(&mut self.big, &mut cv, cx, fh * 0.55, &local_time(seiza_common::clock_fmt()), rgba(p.text, 1.0));
            Self::centered(&mut self.small, &mut cv, cx, fh * 0.55 + 36.0, &local_time(c"%a %d %b").to_lowercase(), rgba(p.text, 0.6));
            Self::centered(&mut self.small, &mut cv, cx, fh * 0.70 + 56.0 + 44.0, quip, rgba(p.text, 0.7));
            Self::centered(&mut self.small, &mut cv, cx, fh * 0.70 + 34.0, &ask, rgba(p.text, 0.9));
            self.base = Some((key, cv));
        }
        let mut cv = Canvas { w, h, px: self.base.as_ref().unwrap().1.px.clone() };

        let (mx, my, r) = moon(fw, fh);
        let moon_key = format!("{r}|{:?}", self.face());
        if self.moon_cache.as_ref().is_none_or(|(k, _)| *k != moon_key) {
            self.moon_cache = Some((moon_key, moon_picture(r, self.face(), self.outfit)));
        }
        let picture = &self.moon_cache.as_ref().unwrap().1;
        let half = picture.w as f32 / 2.0;
        cv.over(picture, (mx - half + r * wiggle(now - self.poked)).round() as i32, (my - half).round() as i32);

        // the password: a sky star woken for each character
        let star = |cv: &mut Canvas, i: usize, scale: f32, alpha: f32| {
            let (x, y, r, _) = sky_star(i as u64);
            let (x, y, r) = (x * fw, y * fh, (r * 2.5).max(9.0) * scale);
            if r > 0.5 {
                glow(cv, x, y, r, rgba(p.star, 0.7 * alpha));
                cv.sparkle(x, y, r, rgba(p.star, alpha));
            }
        };
        for (n, &(i, born)) in self.lit.iter().enumerate() {
            let wave = if status == Status::Checking { 1.0 + 0.22 * (now * 7.0 - n as f32 * 0.7).sin() } else { 1.0 };
            star(&mut cv, i, bloom((now - born) / 0.55) * wave, ((now - born) / 0.12).min(1.0));
        }
        for &(i, since, life) in &self.dying {
            let t = 1.0 - (now - since) / life;
            let flicker = if life > 0.5 { (now * 40.0).sin().abs() } else { 1.0 };
            star(&mut cv, i, t, t * flicker);
        }

        // the song: the line being sung, with the one before and the one after it quieter
        if let Some(lines) = &self.lyrics {
            for (i, (line, alpha)) in lines.iter().zip([0.35, 0.9, 0.35]).enumerate() {
                let s = fit(&mut self.small, line, fw * 0.8);
                Self::centered(&mut self.small, &mut cv, cx, fh * 0.70 + 164.0 + 28.0 * i as f32, &s, rgba(p.text, alpha));
            }
        }

        cv.px.iter_mut().for_each(|px| *px |= 0xFF00_0000); // blending rounds alpha down to 254; the sky must be opaque
        cv
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_battery_shows_in_the_corner_only_when_there_is_one() {
        let corner = |bat: Option<(u32, bool)>| {
            let mut ui = Ui::new();
            (ui.battery, ui.battery_read) = (bat, Some(Instant::now())); // a fixed reading, so the test does not depend on the machine
            let cv = ui.render(640, 360, 0, Status::Idle);
            (cv.h - 90..cv.h).flat_map(|y| (cv.w - 140..cv.w).map(move |x| (x, y))).map(|(x, y)| cv.px[y * cv.w + x]).collect::<Vec<_>>()
        };
        assert_ne!(corner(Some((80, false))), corner(None));
        assert_ne!(corner(Some((80, false))), corner(Some((10, false))), "a nearly empty battery looks different");
    }

    fn woken(ui: &Ui) -> Vec<usize> {
        ui.lit.iter().map(|l| l.0).collect()
    }

    #[test]
    fn typing_wakes_different_visible_stars_and_backspace_puts_the_last_to_sleep() {
        let mut ui = Ui::new();
        ui.render(640, 360, 5, Status::Idle);
        let five = woken(&ui);
        assert_eq!(five.iter().collect::<std::collections::HashSet<_>>().len(), 5);
        assert!(five.iter().all(|&i| {
            let s = sky_star(i as u64);
            !hidden(s.0, s.1)
        }));
        ui.render(1920, 1080, 5, Status::Idle);
        assert_eq!(woken(&ui), five, "another monitor shows the same stars");
        ui.render(640, 360, 4, Status::Idle);
        assert_eq!(woken(&ui), five[..4]);
        ui.render(640, 360, 0, Status::Idle);
        assert!(woken(&ui).is_empty(), "escape");
    }

    #[test]
    fn stars_stay_while_checking_and_go_out_when_wrong() {
        let mut ui = Ui::new();
        ui.render(640, 360, 6, Status::Idle);
        ui.render(640, 360, 0, Status::Checking);
        assert_eq!(woken(&ui).len(), 6);
        ui.render(640, 360, 0, Status::Wrong);
        assert!(woken(&ui).is_empty());
        assert_eq!(ui.dying.len(), 6);
        ui.render(640, 360, 1, Status::Idle);
        assert_eq!(woken(&ui).len(), 1);
    }

    #[test]
    fn a_very_long_password_still_draws() {
        let mut ui = Ui::new();
        ui.render(640, 360, 200, Status::Idle);
        assert_eq!(woken(&ui).len(), 200);
    }

    #[test]
    fn a_woken_star_is_visibly_brighter() {
        let mut ui = Ui::new();
        let before = ui.render(640, 360, 0, Status::Idle);
        ui.render(640, 360, 1, Status::Idle);
        std::thread::sleep(std::time::Duration::from_millis(700)); // past the pop
        let after = ui.render(640, 360, 1, Status::Idle);
        let s = sky_star(woken(&ui)[0] as u64);
        let at = (s.1 * 359.0) as usize * 640 + (s.0 * 639.0) as usize;
        assert_ne!(before.px[at], after.px[at]);
    }

    #[test]
    fn a_wrong_password_still_shows_with_lines_off() {
        let mut ui = Ui::new();
        ui.lines = false;
        let idle = ui.render(640, 360, 0, Status::Idle);
        let wrong = ui.render(640, 360, 0, Status::Wrong);
        assert!(idle.px != wrong.px, "nothing says the password was rejected");
    }

    #[test]
    fn the_password_is_asked_for_until_typing_starts_even_with_lines_off() {
        let row = |typed| {
            let mut ui = Ui::new();
            ui.lines = false;
            let cv = ui.render(640, 360, typed, Status::Idle);
            cv.px[640 * 250..640 * 285].to_vec() // where the question sits; no star is ever woken behind it
        };
        assert!(row(0) != row(1));
    }

    #[test]
    fn the_lock_screen_is_fully_opaque() {
        let mut ui = Ui::new();
        for (typed, st) in [(0, Status::Idle), (5, Status::Checking), (3, Status::Wrong)] {
            let cv = ui.render(640, 360, typed, st);
            assert!(cv.px.iter().all(|p| p >> 24 == 0xFF), "a see-through pixel would show the session behind the lock");
        }
    }

    #[test]
    fn the_moon_shows_a_face_after_enough_pokes() {
        let mut ui = Ui::new();
        ui.magic = false;
        assert!(!ui.poke(960.0, 291.6, 1920.0, 1080.0), "an ordinary night");
        ui.magic = true;
        assert!(!ui.poke(0.0, 0.0, 1920.0, 1080.0), "a miss");
        for _ in 0..POKES - 1 {
            assert!(ui.poke(960.0, 291.6, 1920.0, 1080.0));
        }
        assert_eq!(ui.face(), None);
        ui.poke(960.0, 291.6, 1920.0, 1080.0);
        assert_eq!(ui.face(), Some(":3"));
    }
}
