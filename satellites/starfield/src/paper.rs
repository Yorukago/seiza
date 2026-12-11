//! The notebook backgrounds: dots, a grid or ruled lines drawn in world space, so they pan and zoom with the
//! windows. Drawn from maths, not from a picture, so they stay sharp at any zoom.

use seiza_common::palette::Rgb;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Backdrop {
    Stars,
    Dots,
    Grid,
    Lines,
}

impl Backdrop {
    pub fn parse(s: &str) -> Backdrop {
        match s.trim() {
            "dots" => Backdrop::Dots,
            "grid" => Backdrop::Grid,
            "lines" => Backdrop::Lines,
            _ => Backdrop::Stars,
        }
    }
}

/// The page and the ink on it.
#[derive(Clone, Copy)]
pub struct Paper {
    pub page: Rgb,
    pub ink: Rgb,
}

fn lum(c: Rgb) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

impl Paper {
    /// `tone` is "dark" (the sky's own color) or "light" (cream); `custom` is a hex color that replaces the page.
    /// The ink is whichever of light or dark reads against the page.
    pub fn new(tone: &str, custom: Option<Rgb>, sky: Rgb, text: Rgb) -> Paper {
        let page = custom.unwrap_or(if tone.trim() == "light" { [0.96, 0.94, 0.88] } else { sky });
        let ink = if lum(page) > 0.5 { [0.25, 0.22, 0.2] } else { text };
        Paper { page, ink }
    }
}

pub fn argb(c: Rgb) -> u32 {
    0xFF00_0000 | ((c[0] * 255.0) as u32) << 16 | ((c[1] * 255.0) as u32) << 8 | (c[2] * 255.0) as u32
}

fn blend(px: &mut u32, ink: Rgb, a: f32) {
    let a = a.clamp(0.0, 1.0);
    let mut out = 0xFF00_0000u32;
    for (i, c) in ink.iter().enumerate() {
        let sh = 16 - 8 * i;
        let old = (*px >> sh & 255) as f32;
        out |= ((old + (c * 255.0 - old) * a) as u32) << sh;
    }
    *px = out;
}

#[allow(clippy::too_many_arguments)]
/// A soft round dot of radius `r` at (x, y).
fn dot(frame: &mut [u32], w: usize, h: usize, x: f32, y: f32, r: f32, ink: Rgb, a: f32) {
    let (x0, x1) = ((x - r - 1.0).floor().max(0.0) as usize, ((x + r + 1.0).ceil().max(0.0) as usize).min(w));
    let (y0, y1) = ((y - r - 1.0).floor().max(0.0) as usize, ((y + r + 1.0).ceil().max(0.0) as usize).min(h));
    for py in y0..y1 {
        for px in x0..x1 {
            let d = ((px as f32 + 0.5 - x).powi(2) + (py as f32 + 0.5 - y).powi(2)).sqrt();
            let cover = (r + 0.5 - d).clamp(0.0, 1.0);
            if cover > 0.0 {
                blend(&mut frame[py * w + px], ink, a * cover);
            }
        }
    }
}

/// A one pixel line across the whole screen, at screen position `at`.
fn line(frame: &mut [u32], w: usize, h: usize, at: f32, horizontal: bool, ink: Rgb, a: f32) {
    let p = at.round();
    if p < 0.0 || p >= if horizontal { h } else { w } as f32 {
        return;
    }
    let p = p as usize;
    if horizontal {
        frame[p * w..(p + 1) * w].iter_mut().for_each(|px| blend(px, ink, a));
    } else {
        (0..h).for_each(|y| blend(&mut frame[y * w + p], ink, a));
    }
}

/// The screen positions of the marks at world spacing `s`, for a camera at (cx, cy) in screen pixels and `zoom`.
fn marks(len: usize, cam: f32, zoom: f32, s: f32) -> Vec<(i64, f32)> {
    let step = s * zoom;
    let first = (cam / step).floor() as i64;
    let last = ((cam + len as f32) / step).ceil() as i64;
    (first..=last).map(|i| (i, i as f32 * step - cam)).collect()
}

#[allow(clippy::too_many_arguments)]
/// Fill `frame` with the page and the pattern. The world point (wx, wy) sits at screen (wx * zoom - cx, wy * zoom - cy).
/// When the spacing shrinks below `MIN` pixels a finer level fades in at half the spacing, so zooming never pops.
pub fn draw(frame: &mut Vec<u32>, w: usize, h: usize, cx: f32, cy: f32, zoom: f32, spacing: f32, kind: Backdrop, paper: Paper) {
    const MIN: f32 = 14.0;
    frame.clear();
    frame.resize(w * h, argb(paper.page));
    // The spacing you asked for, doubled while zoomed out far enough that the marks would crowd (under MIN pixels apart).
    let base = spacing.max(4.0);
    let mut s = base;
    while s * zoom < MIN {
        s *= 2.0;
    }
    // Just after a doubling the old, finer marks fade out instead of vanishing: 1 right after, 0 as the next doubling nears.
    let fine = if s > base { ((s * zoom - MIN) / MIN).clamp(0.0, 1.0) } else { 0.0 };
    let r = (1.25 * zoom.sqrt()).clamp(0.9, 3.2);
    match kind {
        Backdrop::Dots => {
            for (level, a) in [(s, 0.55), (s / 2.0, 0.55 * fine)] {
                if a <= 0.0 {
                    continue;
                }
                let coarse = level == s;
                let (xs, ys) = (marks(w, cx, zoom, level), marks(h, cy, zoom, level));
                for &(j, y) in &ys {
                    for &(i, x) in &xs {
                        if coarse || i % 2 != 0 || j % 2 != 0 {
                            // the half spacing level holds the points the coarse one lacks
                            dot(frame, w, h, x, y, r, paper.ink, a);
                        }
                    }
                }
            }
        }
        Backdrop::Grid | Backdrop::Lines => {
            for (level, a) in [(s, 0.28), (s / 2.0, 0.28 * fine)] {
                if a <= 0.0 {
                    continue;
                }
                let coarse = level == s;
                for (j, y) in marks(h, cy, zoom, level) {
                    if coarse || j % 2 != 0 {
                        line(frame, w, h, y, true, paper.ink, a);
                    }
                }
                if kind == Backdrop::Grid {
                    for (i, x) in marks(w, cx, zoom, level) {
                        if coarse || i % 2 != 0 {
                            line(frame, w, h, x, false, paper.ink, a);
                        }
                    }
                }
            }
        }
        Backdrop::Stars => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper() -> Paper {
        Paper::new("dark", None, [0.05, 0.05, 0.1], [0.9, 0.9, 0.9])
    }

    #[test]
    fn dots_sit_on_the_world_grid_and_the_page_stays_clean_between() {
        let mut f = Vec::new();
        // spacing 32 at zoom 1, camera at 0: a dot at screen (32, 32), none at (48, 48)
        draw(&mut f, 100, 100, 0.0, 0.0, 1.0, 32.0, Backdrop::Dots, paper());
        assert_ne!(f[32 * 100 + 32], argb(paper().page));
        assert_eq!(f[48 * 100 + 48], argb(paper().page));
    }

    #[test]
    fn panning_the_camera_moves_the_dots() {
        let mut f = Vec::new();
        draw(&mut f, 100, 100, 10.0, 0.0, 1.0, 32.0, Backdrop::Dots, paper());
        assert_ne!(f[32 * 100 + 22], argb(paper().page)); // the dot that was at x=32 is now at x=22
    }

    #[test]
    fn zooming_far_out_never_makes_a_solid_blur() {
        let mut f = Vec::new();
        draw(&mut f, 200, 200, 0.0, 0.0, 0.05, 32.0, Backdrop::Grid, paper());
        let marked = f.iter().filter(|&&p| p != argb(paper().page)).count();
        assert!(marked < f.len() / 2, "{marked} of {} pixels inked", f.len());
    }

    #[test]
    fn light_paper_gets_dark_ink() {
        let p = Paper::new("light", None, [0.05, 0.05, 0.1], [0.9, 0.9, 0.9]);
        assert!(lum(p.ink) < 0.5);
        let c = Paper::new("dark", Some([1.0, 1.0, 1.0]), [0.05, 0.05, 0.1], [0.9, 0.9, 0.9]);
        assert!(lum(c.ink) < 0.5, "a custom light page also flips the ink");
    }
}
