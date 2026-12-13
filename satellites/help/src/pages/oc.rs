//! The page about yoru and seiza. Everything on it comes from `~/.config/seiza/about`, which yoru writes:
//! nothing about the characters is built into the program.
//!
//! The file is plain text, one card per `[name]` line, then `key: value` rows under it:
//!
//! ```text
//! # a comment
//! [name]
//! key: value
//! a longer value
//!   can go on indented lines
//! ```
//!
//! A line with no `key:` becomes a plain note row. Lines before the first `[name]` are ignored. A blank
//! line inside indented text starts a new paragraph. `about`, `lore`, `story` and any long value get a section
//! of their own, `likes` and `fragrance note` (`Family - a, b`) become tags, `afflatus` sits under the portrait.
//! A picture at `~/.config/seiza/art/<name in lowercase>.png` replaces the drawn stand-in.
//!
//! This part is the parser and the wording of the empty page, which need no drawing to test.

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use super::{Fonts, Page};
use seiza_common::{
    draw::{Canvas, png_fit},
    kit,
    palette::{Rgb, palette, rgba},
};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Card {
    pub name: String,
    pub rows: Vec<(String, String)>, // (key, value); an empty key is a note
}

pub fn path() -> PathBuf {
    seiza_common::config::path("about")
}

/// What the page says when the file is missing or has no cards: where to put it and its shape.
pub const EMPTY_NOTE: &str = "nothing here yet..";
pub const EMPTY_HOW: &str = "write ~/.config/seiza/about and this page fills in: a [name] line starts a card, and key: value lines under it are its rows.";
pub const EXAMPLE: [&str; 4] = ["[name]", "key: value", "another key: another value", "a line with no key is just a note"];

pub fn parse(text: &str) -> Vec<Card> {
    let mut cards: Vec<Card> = vec![];
    let mut blank = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            blank |= line.is_empty();
            continue;
        }
        let parted = std::mem::take(&mut blank);
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            cards.push(Card { name: name.trim().to_string(), rows: vec![] });
            continue;
        }
        let Some(card) = cards.last_mut() else { continue };
        let indented = raw.starts_with([' ', '\t']);
        match (indented, card.rows.last_mut(), line.split_once(':')) {
            (true, Some(last), _) => {
                if !last.1.is_empty() {
                    last.1.push(if parted { '\n' } else { ' ' });
                }
                last.1.push_str(line); // an indented line carries on the row above
            }
            (_, _, Some((k, v))) if !k.trim().is_empty() => card.rows.push((k.trim().to_string(), v.trim().to_string())),
            _ => card.rows.push((String::new(), line.to_string())),
        }
    }
    cards
}

/// (name, description) pairs for the help search: "yoru: likes" -> its value, and a card's notes under its name.
pub fn search_rows(cards: &[Card]) -> Vec<(String, String)> {
    cards
        .iter()
        .flat_map(|c| c.rows.iter().map(move |(k, v)| (if k.is_empty() { c.name.clone() } else { format!("{}: {k}", c.name) }, v.replace('\n', " "))))
        .collect()
}

pub struct Oc {
    path: PathBuf,
    cards: Vec<Card>,
    stamp: Option<SystemTime>, // when the file was last read, so an edit shows up by itself
}

impl Oc {
    pub fn new() -> Oc {
        Oc::at(path())
    }

    pub fn at(path: PathBuf) -> Oc {
        let mut oc = Oc { path, cards: vec![], stamp: None };
        oc.reload();
        oc
    }

    fn modified(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path).and_then(|m| m.modified()).ok()
    }

    fn reload(&mut self) {
        self.stamp = self.modified();
        self.cards = std::fs::read_to_string(&self.path).map(|t| parse(&t)).unwrap_or_default();
    }
}

const GAP: f32 = 18.0;
const KEY_W: f32 = 120.0;
const LINE: f32 = 20.0;
const PAD: f32 = 22.0;
const SKY_H: f32 = 250.0;
const ARCH: (f32, f32) = (190.0, 220.0);
const SPIDER_LILY: Rgb = [0.88, 0.34, 0.42];

/// A value broken into lines for `room` pixels.
fn lines(f: &mut Fonts, value: &str, room: f32) -> Vec<String> {
    let out = kit::wrap(f.body, value, room.max(40.0));
    if out.is_empty() { vec![String::new()] } else { out }
}

/// Each character's colour. The two this page was made for have their own; anyone else is pink.
fn hue(name: &str) -> Rgb {
    match name.to_lowercase().as_str() {
        "yoru" => SPIDER_LILY,
        "seiza" => palette().ice,
        _ => palette().pink,
    }
}

/// Points along a quadratic curve.
fn curve(a: (f32, f32), c: (f32, f32), b: (f32, f32)) -> Vec<(f32, f32)> {
    (0..=16)
        .map(|i| {
            let t = i as f32 / 16.0;
            let u = 1.0 - t;
            (u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1)
        })
        .collect()
}

fn dot(c: &mut Canvas, x: f32, y: f32, r: f32, col: [f32; 4]) {
    c.round_rect(x - r, y - r, r * 2.0, r * 2.0, r, col);
}

/// The picture for `name`, centred on (cx, cy) in a box `s` across: their art if there is some, else a
/// drawn stand-in (a spider lily, a planetarium projector, or a star).
fn portrait(c: &mut Canvas, art: &Path, name: &str, cx: f32, cy: f32, s: f32) {
    let p = palette();
    let name = name.to_lowercase();
    if let Some(pic) = std::fs::read(art.join(format!("{name}.png"))).ok().and_then(|d| png_fit(&d, s, s)) {
        c.over(&pic, (cx - pic.w as f32 / 2.0) as i32, (cy - pic.h as f32 / 2.0) as i32);
        return;
    }
    let k = s / 200.0; // the stand-ins are drawn on a 200 x 200 grid around the centre
    let at = |x: f32, y: f32| (cx + x * k, cy + y * k);
    match name.as_str() {
        "yoru" => {
            c.polyline(&curve(at(0.0, 10.0), at(10.0, 55.0), at(-4.0, 95.0)), 3.0 * k, rgba([0.43, 0.56, 0.48], 1.0));
            for i in -3i32..=3 {
                let a = -90.0 + i as f32 * 38.0;
                let side = if i > 0 { 1.0 } else { -1.0 };
                let polar = |r: f32, d: f32| {
                    let t = (a + d * side).to_radians();
                    at(r * t.cos(), r * t.sin() + 10.0)
                };
                c.polyline(&curve(at(0.0, 10.0), polar(52.0, -4.0), polar(62.0, 26.0)), 5.0 * k, rgba(SPIDER_LILY, 1.0));
                let tip = polar(86.0, 32.0);
                c.polyline(&curve(at(0.0, 10.0), polar(80.0, 8.0), tip), 1.5 * k.max(0.8), rgba(SPIDER_LILY, 0.8));
                dot(c, tip.0, tip.1, 3.0 * k, rgba(p.star, 1.0));
            }
        }
        "seiza" => {
            for x in [-78.0, -40.0, 0.0, 40.0, 78.0] {
                let y = if x == 0.0 { -83.0 } else { -70.0 };
                let (sx, sy) = at(x, y);
                c.polyline(&[at(0.0, 35.0), (sx, sy)], 1.0, rgba(p.ice, 0.35));
                c.sparkle(sx, sy, if x == 0.0 { 11.0 } else { 7.0 } * k, rgba(p.star, 1.0));
            }
            c.polyline(&[at(-16.0, 68.0), at(-27.0, 95.0), at(27.0, 95.0), at(16.0, 68.0)], 3.0 * k, rgba(p.glow, 1.0));
            let (bx, by) = at(0.0, 45.0);
            dot(c, bx, by, 30.0 * k, rgba(p.glow, 1.0));
            dot(c, bx, by, 27.0 * k, rgba(p.dust, 1.0));
            for (x, y) in [(-10.0, 36.0), (9.0, 33.0), (0.0, 50.0), (15.0, 50.0), (-15.0, 53.0)] {
                let (x, y) = at(x, y);
                dot(c, x, y, 3.5 * k, rgba(p.ice, 1.0));
            }
        }
        _ => c.sparkle(cx, cy, 60.0 * k, rgba(p.star, 1.0)),
    }
}

/// The shared sky: each character in a ring, joined to the next by a dotted line.
fn sky(c: &mut Canvas, f: &mut Fonts, art: &Path, cards: &[Card]) {
    let (w, p) = (c.w as f32, palette());
    for i in 0..46 {
        dot(c, ((i * 197) % 997) as f32 / 997.0 * w, ((i * 89) % 241) as f32, 1.0 + (i % 3) as f32 * 0.5, rgba(p.text, 0.3));
    }
    let spots: Vec<(f32, f32)> = (0..cards.len()).map(|i| (w * (i as f32 + 0.5) / cards.len() as f32, if i % 2 == 0 { 105.0 } else { 93.0 })).collect();
    for pair in spots.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        for (i, half) in [curve(a, (a.0 + (b.0 - a.0) * 0.25, a.1 - 70.0), mid), curve(mid, (a.0 + (b.0 - a.0) * 0.75, b.1 + 82.0), b)].iter().enumerate() {
            for &(x, y) in half.iter().skip(i) {
                dot(c, x, y, 1.5, rgba(p.star, 0.8));
            }
        }
        c.sparkle(mid.0, mid.1, 10.0, rgba(p.star, 1.0));
    }
    for (card, &(x, y)) in cards.iter().zip(&spots) {
        let col = hue(&card.name);
        let ring: Vec<(f32, f32)> = (0..=64).map(|i| i as f32 / 64.0 * std::f32::consts::TAU).map(|a| (x + 84.0 * a.cos(), y + 84.0 * a.sin())).collect();
        dot(c, x, y, 84.0, rgba(p.sky, 1.0));
        dot(c, x, y, 84.0, rgba(col, 0.09));
        c.polyline(&ring, 1.2, rgba(col, 0.45));
        portrait(c, art, &card.name, x, y, 120.0);
        let tw = f.title.width(&card.name);
        f.title.draw(c, x - tw / 2.0, y + 118.0, &card.name, rgba(p.text, 0.95));
    }
}

/// Text in the middle of `x..x + w`.
fn centred(c: &mut Canvas, font: &mut seiza_common::draw::Text, x: f32, w: f32, base: f32, s: &str, col: [f32; 4]) -> (f32, f32) {
    let tw = font.width(s);
    let left = x + (w - tw) / 2.0;
    font.draw(c, left, base, s, col);
    (left, left + tw)
}

/// Comma-separated values as rounded tags, wrapping inside `room`; returns the height used.
fn tags(c: &mut Canvas, f: &mut Fonts, x: f32, y: f32, room: f32, list: &str, col: Rgb) -> f32 {
    let p = palette();
    let (mut tx, mut ty) = (x, y);
    for tag in list.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        let tw = f.small.width(tag) + 22.0;
        if tx > x && tx + tw > x + room {
            (tx, ty) = (x, ty + 32.0);
        }
        c.round_rect(tx, ty, tw, 26.0, 13.0, rgba(col, 0.55));
        c.round_rect(tx + 1.0, ty + 1.0, tw - 2.0, 24.0, 12.0, rgba(p.sky, 1.0));
        f.small.draw(c, tx + 11.0, ty + 17.0, tag, rgba(p.text, 0.9));
        tx += tw + 8.0;
    }
    ty + 26.0 - y
}

fn is_tags(key: &str) -> bool {
    matches!(key, "likes" | "fragrance note" | "fragrance")
}

fn is_prose(key: &str, value: &str) -> bool {
    !is_tags(key) && (matches!(key, "" | "about" | "lore" | "story" | "look") || value.len() > 80 || value.contains('\n'))
}

/// One character's placard at (x, y), `w` wide: portrait arch, long text, short facts, then tags.
/// Text section `i` (and after the last, the facts) starts no higher than `level[i]` below `y`, so partners line up.
/// Returns (height, where each of those started); on a canvas with no rows it only measures.
#[allow(clippy::too_many_arguments)]
fn placard(c: &mut Canvas, f: &mut Fonts, art: &Path, card: &Card, x: f32, y: f32, w: f32, named: bool, level: &[f32]) -> (f32, Vec<f32>) {
    let p = palette();
    let col = hue(&card.name);
    let (left, room, mid) = (x + PAD, w - PAD * 2.0, x + w / 2.0);

    let (ax, ay, r) = (mid - ARCH.0 / 2.0, y + PAD, ARCH.0 / 2.0);
    let mut arch = vec![(ax, ay + ARCH.1)];
    arch.extend((0..=32).map(|i| std::f32::consts::PI * (1.0 + i as f32 / 32.0)).map(|a| (mid + r * a.cos(), ay + r + r * a.sin())));
    arch.extend([(ax + ARCH.0, ay + ARCH.1), (ax, ay + ARCH.1)]);
    c.polyline(&arch, 2.0, rgba(col, 0.45));
    portrait(c, art, &card.name, mid, ay + ARCH.1 * 0.55, ARCH.0 - 30.0);
    let mut cy = ay + ARCH.1 + 14.0;

    if named {
        centred(c, f.title, x, w, cy + 20.0, &card.name, rgba(p.text, 0.95));
        cy += 32.0;
    }
    if let Some((_, v)) = card.rows.iter().find(|(k, _)| k == "afflatus") {
        let (a, b) = centred(c, f.small, x, w, cy + 14.0, v, rgba(col, 1.0));
        c.sparkle(a - 14.0, cy + 9.0, 6.0, rgba(col, 1.0));
        c.sparkle(b + 14.0, cy + 9.0, 6.0, rgba(col, 1.0));
        cy += 26.0;
    }

    let head = |c: &mut Canvas, f: &mut Fonts, cy: f32, title: &str| {
        c.sparkle(left + 5.0, cy + 17.0, 5.0, rgba(col, 0.9));
        f.small.draw(c, left + 16.0, cy + 22.0, title, rgba(p.text, 0.55));
        cy + 34.0
    };
    let mut starts = vec![];
    let line_up = |cy: f32, starts: &mut Vec<f32>| {
        let cy = cy.max(y + level.get(starts.len()).copied().unwrap_or(0.0));
        starts.push(cy - y);
        cy
    };
    for (k, v) in card.rows.iter().filter(|(k, v)| k != "afflatus" && is_prose(k, v)) {
        cy = line_up(cy, &mut starts);
        cy = if k.is_empty() { cy + 8.0 } else { head(c, f, cy, k) };
        for (i, paragraph) in v.split('\n').enumerate() {
            cy += if i > 0 { 10.0 } else { 0.0 };
            for l in lines(f, paragraph, room) {
                f.body.draw(c, left, cy + 13.0, &l, rgba(p.text, 0.85));
                cy += LINE;
            }
        }
    }

    cy = line_up(cy, &mut starts);
    let facts: Vec<_> = card.rows.iter().filter(|(k, v)| k != "afflatus" && !is_tags(k) && !is_prose(k, v)).collect();
    if !facts.is_empty() {
        c.round_rect(left, cy + 12.0, room, 1.0, 0.0, rgba(p.glow, 0.3));
        cy += 24.0;
    }
    for (k, v) in facts {
        f.small.draw(c, left, cy + 13.0, k, rgba(p.text, 0.5));
        for l in lines(f, v, room - KEY_W - 12.0) {
            f.body.draw(c, left + KEY_W + 12.0, cy + 13.0, &l, rgba(p.text, 0.95));
            cy += LINE;
        }
        cy += 6.0;
    }

    for (k, v) in card.rows.iter().filter(|(k, _)| is_tags(k)) {
        cy = head(c, f, cy, k);
        let list = match v.split_once(" - ") {
            Some((family, list)) if k != "likes" => {
                f.body.draw(c, left, cy + 13.0, family, rgba(p.text, 0.95));
                cy += LINE + 8.0;
                list
            }
            _ => v,
        };
        cy += tags(c, f, left, cy, room, list, col);
    }
    (cy + PAD - y, starts)
}

impl Page for Oc {
    fn name(&self) -> &'static str {
        "yoru & seiza"
    }

    fn blurb(&self) -> String {
        if self.cards.is_empty() { "nothing here yet.. it fills in from ~/.config/seiza/about.".into() } else { "from ~/.config/seiza/about: edit it and this page updates.".into() }
    }

    fn rows(&self) -> Vec<(String, String)> {
        search_rows(&self.cards)
    }

    fn tick(&mut self) -> bool {
        if self.modified() == self.stamp {
            return false;
        }
        self.reload();
        true
    }

    fn draw(&mut self, cv: &mut Canvas, f: &mut Fonts, scroll: f32) -> f32 {
        let (w, p) = (cv.w as f32, palette());
        if self.cards.is_empty() {
            let (w2, empty_h) = (w.min(760.0), 230.0);
            let mut c = Canvas { w: cv.w, h: empty_h as usize, px: vec![0; cv.w * empty_h as usize] };
            kit::card(&mut c, f.small, 0.0, 0.0, w2, empty_h, EMPTY_NOTE);
            let how = kit::wrap(f.body, EMPTY_HOW, w2 - 36.0);
            let mut y = kit::CARD_HEAD + 28.0;
            for l in &how {
                f.body.draw(&mut c, 18.0, y, l, rgba(p.text, 0.8));
                y += LINE;
            }
            y += 6.0;
            f.small.draw(&mut c, 18.0, y + 8.0, "like this:", rgba(p.text, 0.5));
            let box_h = EXAMPLE.len() as f32 * 18.0 + 16.0;
            c.round_rect(18.0, y + 18.0, w2 - 36.0, box_h, 10.0, rgba(p.text, 0.1));
            c.round_rect(19.0, y + 19.0, w2 - 38.0, box_h - 2.0, 9.0, rgba(p.sky, 0.9));
            for (i, l) in EXAMPLE.iter().enumerate() {
                f.small.draw(&mut c, 32.0, y + 18.0 + 20.0 + i as f32 * 18.0, l, rgba(p.text, 0.7));
            }
            cv.over(&c, 0, -(scroll as i32));
            return empty_h;
        }

        let art = self.path.with_file_name("art");
        let cols = if w >= 900.0 { 2 } else { 1 };
        let cw = (w - GAP * (cols - 1) as f32) / cols as f32;
        let named = cols == 1; // side by side, the names in the sky already sit over their placards
        let mut none = Canvas { w: cv.w, h: 0, px: vec![] };

        // placards go in rows: the nth section of each starts level, and each row is as tall as its tallest
        let mut spots = vec![];
        let mut y = SKY_H + GAP;
        for row in self.cards.chunks(cols) {
            let mut level: Vec<f32> = vec![];
            loop {
                let starts: Vec<Vec<f32>> = row.iter().map(|card| placard(&mut none, f, &art, card, 0.0, 0.0, cw, named, &level).1).collect();
                let Some(next) = starts.iter().filter_map(|s| s.get(level.len())).copied().reduce(f32::max) else { break };
                level.push(next);
            }
            let h = row.iter().map(|card| placard(&mut none, f, &art, card, 0.0, 0.0, cw, named, &level).0).fold(0.0, f32::max);
            spots.extend((0..row.len()).map(|i| (i as f32 * (cw + GAP), y, h, level.clone())));
            y += h + GAP;
        }
        let height = (y - GAP).ceil();
        let mut c = Canvas { w: cv.w, h: height as usize, px: vec![0; cv.w * height as usize] };
        sky(&mut c, f, &art, &self.cards);
        for (card, (x, y, h, level)) in self.cards.iter().zip(spots) {
            c.round_rect(x, y, cw, h, 16.0, rgba(p.glow, 0.3));
            c.round_rect(x + 1.0, y + 1.0, cw - 2.0, h - 2.0, 15.0, rgba(p.panel, 1.0));
            placard(&mut c, f, &art, card, x, y, cw, named, &level);
        }
        cv.over(&c, 0, -(scroll as i32));
        height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "ignored before any card\n# a comment\n[First]\nkey: value one\n  continues here\nother key:  spaced  \na plain note\n\n[Second one]\nlikes: a: b\n: no key\n";

    #[test]
    fn cards_rows_and_continuations() {
        let c = parse(SAMPLE);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].name, "First");
        assert_eq!(c[0].rows, [("key".into(), "value one continues here".into()), ("other key".into(), "spaced".into()), (String::new(), "a plain note".into())]);
        assert_eq!(c[1].name, "Second one");
        assert_eq!(c[1].rows[0], ("likes".to_string(), "a: b".to_string()), "only the first colon splits");
        assert_eq!(c[1].rows[1], (String::new(), ": no key".to_string()), "an empty key is a note");
    }

    #[test]
    fn long_text_keeps_its_paragraphs_and_searches_as_one_line() {
        let c = parse("[A]\nlore:\n  first line\n  goes on\n\n  second paragraph\n\nlikes: tea\n");
        assert_eq!(c[0].rows, [("lore".into(), "first line goes on\nsecond paragraph".into()), ("likes".into(), "tea".into())]);
        assert_eq!(search_rows(&c)[0].1, "first line goes on second paragraph");
    }

    #[test]
    fn a_picture_in_the_art_folder_takes_the_place_of_the_stand_in() {
        let path = temp("art");
        std::fs::write(&path, "[Yoru]\nafflatus: Spirit\n").unwrap();
        let (before, _) = draw(&mut Oc::at(path.clone()), 1420, 900);
        let art = path.parent().unwrap().join("art");
        std::fs::create_dir_all(&art).unwrap();
        let mut enc = png::Encoder::new(std::fs::File::create(art.join("yoru.png")).unwrap(), 4, 4);
        enc.set_color(png::ColorType::Rgb);
        enc.write_header().unwrap().write_image_data(&[0, 255, 0].repeat(16)).unwrap();
        let (after, _) = draw(&mut Oc::at(path.clone()), 1420, 900);
        let green = |c: &Canvas| c.px.iter().filter(|&&p| p == 0xFF00_FF00).count();
        assert_eq!(green(&before), 0);
        assert!(green(&after) > 1000, "scaled up to fill the frame: {}", green(&after));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn partners_facts_line_up_however_long_their_lore_is() {
        let path = temp("level");
        std::fs::write(&path, "[A]\nlore: short\nlook: red\nmedium: x\nlikes: tea\n[A]\nlore:\n  one\n\n  two\n\n  three\nlook: red\nmedium: x\nlikes: tea\n").unwrap();
        let (cv, h) = draw(&mut Oc::at(path.clone()), 1420, 1200);
        let right = (1420 - GAP as usize) / 2 + GAP as usize;
        let row = |y: usize, x: usize| cv.px[y * 1420 + x..y * 1420 + x + 600].to_vec();
        for y in h as usize - 170..h as usize {
            assert_eq!(row(y, 20), row(y, right + 20), "row {y}");
        }
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn nothing_parses_to_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("just text\nmore: text").is_empty(), "no card to put them in");
        assert_eq!(parse("[empty]"), [Card { name: "empty".into(), rows: vec![] }]);
    }

    #[test]
    fn search_rows_name_their_card() {
        let rows = search_rows(&parse(SAMPLE));
        assert_eq!(rows[0], ("First: key".to_string(), "value one continues here".to_string()));
        assert_eq!(rows[2], ("First".to_string(), "a plain note".to_string()));
        assert_eq!(rows.len(), 5);
    }

    #[test]
    fn the_file_lives_in_the_seiza_config_dir() {
        assert!(path().ends_with("seiza/about"));
        assert!(EMPTY_HOW.contains("~/.config/seiza/about"));
    }

    fn draw(page: &mut Oc, w: usize, h: usize) -> (Canvas, f32) {
        use seiza_common::draw::{shared_font, Text};
        let font = shared_font();
        let (mut t, mut b, mut s) = (Text::new(font.clone(), 24.0), Text::new(font.clone(), 15.0), Text::new(font, 13.0));
        let mut cv = Canvas { w, h, px: vec![0; w * h] };
        let height = page.draw(&mut cv, &mut Fonts { title: &mut t, body: &mut b, small: &mut s }, 0.0);
        (cv, height)
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("seiza-oc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("about")
    }

    #[test]
    fn a_missing_file_gets_a_friendly_note_and_nothing_made_up() {
        let mut page = Oc::at(temp("missing"));
        assert!(page.rows().is_empty() && page.blurb().contains("~/.config/seiza/about"));
        let (cv, h) = draw(&mut page, 1420, 700);
        assert!(h > 100.0 && cv.px.iter().any(|&p| p != 0));
        assert!(!page.tick(), "still missing: no change");
    }

    #[test]
    fn cards_from_the_file_draw_in_columns_and_are_searchable() {
        let path = temp("cards");
        std::fs::write(&path, "[One]\nkey: a value\nsome note that is long enough to wrap onto a second line when the card is narrow, and then a third line as well, just to be sure\n[Two]\nother: thing\n").unwrap();
        let mut page = Oc::at(path.clone());
        assert_eq!(page.cards.len(), 2);
        assert_eq!(page.rows().len(), 3);
        let (_, wide) = draw(&mut page, 1420, 700);
        let (_, narrow) = draw(&mut page, 500, 700);
        assert!(narrow > wide, "one column is taller than two: {narrow} vs {wide}");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn editing_the_file_updates_the_page() {
        let path = temp("edit");
        std::fs::write(&path, "[One]\nk: v\n").unwrap();
        let mut page = Oc::at(path.clone());
        assert!(!page.tick(), "nothing changed yet");
        std::fs::write(&path, "[One]\nk: v\n[Two]\nk: w\n").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
        assert!(page.tick(), "the edit shows up");
        assert_eq!(page.cards.len(), 2);
        assert!(!page.tick());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
