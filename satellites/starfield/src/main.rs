//! seiza-starfield: a parallax starfield wallpaper for Seiza.
//!
//! Draws into a layer-shell background surface and follows the camera that
//! `seiza subscribe` streams, so the sky drifts as you pan and spreads out as
//! you zoom. Deeper layers move less than nearer ones.
use seiza_common::Season;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::{
    thread,
    time::{Duration, Instant},
};

mod paper;
mod sound;

use paper::{Backdrop, Paper};
use seiza_common::{
    palette::{hex, palette},
    art,
    draw::{shared_font, Canvas, Text},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            channel,
            timer::{TimeoutAction, Timer},
            EventLoop,
        },
        calloop_wayland_source::WaylandSource,
        client::{
            globals::registry_queue_init,
            protocol::{wl_output, wl_shm, wl_surface},
            Connection, QueueHandle,
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{Anchor, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};

const FRAME: Duration = Duration::from_millis(33);
const STILL: Duration = Duration::from_millis(66); // a still camera: twinkling reads the same at half the rate
const CALM: Duration = Duration::from_millis(500); // the wait between looks when a still backdrop has nothing to draw

const GLIDING: Duration = Duration::from_millis(16); // a moving camera, beside windows that move at the screen's rate
const BATTERY_CHECK: Duration = Duration::from_secs(5);

/// The wait before the next frame. On battery the sky is a picture: it keeps looking at FRAME, so a move starts at once
/// and goes at that rate, and draws only when something changed.
fn frame_delay(calm: bool, saving: bool, moving: bool) -> Duration {
    if saving { FRAME } else if calm { CALM } else if moving { GLIDING } else { FRAME }
}

/// Whether this wake-up should leave the last frame up. The timer keeps its pace, so a move is seen at once;
/// only the drawing is skipped. Battery and calm waits are already longer than this.
fn skip(calm: bool, saving: bool, busy: bool, since_draw: Duration) -> bool {
    !calm && !saving && !busy && since_draw + FRAME / 2 < STILL
}

/// What we need from the compositor's state line.
#[derive(Clone, Copy)]
struct Cam {
    x: f64,
    y: f64,
    zoom: f64,
    screen: (f64, f64),
}

/// A Seiza star (workspace), in world coordinates.
#[derive(Clone)]
struct SkyStar {
    name: String,
    x: f64,
    y: f64,
    windows: u64,
    current: bool,
    rgb: [f32; 3],
}

/// One state line: the camera and the stars.
struct Msg {
    overview: bool,
    cam: Cam,
    stars: Vec<SkyStar>,
    links: Vec<(usize, usize)>,
}

/// An inked thread between two points: a gentle arc, drawn twice with a small wobble.
fn thread(px: &mut [u32], w: usize, h: usize, a: (f32, f32), b: (f32, f32), seed: u64, color: [f32; 3]) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy).max(1.0);
    let bend = len * (0.08 + (seed % 5) as f32 * 0.02) * if seed.is_multiple_of(2) { 1.0 } else { -1.0 };
    let ctrl = ((a.0 + b.0) / 2.0 - dy / len * bend, (a.1 + b.1) / 2.0 + dx / len * bend);
    for pass in 0..2 {
        let steps = (len / 1.6).ceil() as i32; // close enough that the dots read as one line
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let (u, v) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t));
            let wob = if pass == 0 { 0.0 } else { 1.8 * (t * 11.0 + seed as f32).sin() + 1.4 };
            let x = u * a.0 + v * ctrl.0 + t * t * b.0 - dy / len * wob;
            let y = u * a.1 + v * ctrl.1 + t * t * b.1 + dx / len * wob;
            let alpha = if pass == 0 { 1.0 } else { 0.45 };
            if s % 3 == 0 {
                glow(px, w, h, x, y, 3.2, color, 0.18 * alpha, false); // soft halo: every third dot is enough, they overlap
            }
            glow(px, w, h, x, y, 1.0, [1.0, 0.97, 0.85], 0.4 * alpha, false); // thin bright core
        }
    }
}

/// A meteor crossing the screen.
struct Shooter {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    age: f32,
    life: f32,
    color: [f32; 3],
}

/// Stream camera updates from the compositor into the event loop.
/// `output` is the monitor this starfield draws for (`--on NAME`); without it, the primary monitor.
fn read_state(tx: channel::Sender<Msg>, output: Option<String>) {
    seiza_common::subscribe(|st| {
        let view = st.view_of(output.as_deref());
        let cam = Cam { x: view.cam.0, y: view.cam.1, zoom: view.zoom, screen: view.screen };
        let stars = st
            .stars
            .iter()
            .map(|s| SkyStar { name: s.name.clone(), x: s.x, y: s.y, windows: s.windows, current: s.name == view.current, rgb: s.rgb })
            .collect();
        tx.send(Msg { overview: view.overview, cam, stars, links: st.links }).is_ok() // false once the main loop is gone
    });
}

// ---- noise and stars ------------------------------------------------------

fn hash(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn unit(h: u64, shift: u32) -> f32 {
    ((h >> shift) & 0xFFFF) as f32 / 65535.0
}

fn vnoise(x: f32, y: f32, seed: u64) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let (u, v) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let c = |dx: i64, dy: i64| unit(hash(seed ^ ((xi as i64 + dx) as u64).wrapping_mul(73856093) ^ ((yi as i64 + dy) as u64).wrapping_mul(19349663)), 0);
    let top = c(0, 0) + (c(1, 0) - c(0, 0)) * u;
    let bot = c(0, 1) + (c(1, 1) - c(0, 1)) * u;
    top + (bot - top) * v
}

fn fbm(x: f32, y: f32, seed: u64) -> f32 {
    (0.5 * vnoise(x, y, seed) + 0.25 * vnoise(x * 2.0, y * 2.0, seed) + 0.125 * vnoise(x * 4.0, y * 4.0, seed)) / 0.875
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where the moon is in its cycle: 0 new, 0.5 full. From the mean month, so within half a day or so.
fn moon_phase(unix: u64) -> f64 {
    const NEW_MOON: f64 = 947_182_440.0; // 2000-01-06 18:14 UTC
    ((unix as f64 - NEW_MOON) / 86_400.0 / 29.530_588_853).rem_euclid(1.0)
}

/// Whether the point (dx, dy) of a moon of radius 1 is sunlit, as seen from the northern hemisphere.
fn moon_lit(dx: f32, dy: f32, phase: f64) -> bool {
    let edge = (1.0 - dy * dy).max(0.0).sqrt() * (std::f64::consts::TAU * phase).cos() as f32;
    if phase < 0.5 { dx > edge } else { dx < -edge }
}

const CLOUD: [u32; 3] = [116, 124, 150];

/// Lays a colour over a pixel; `a` is out of 256.
fn veil(p: &mut u32, c: [u32; 3], a: u32) {
    let mix = |shift: u32, c: u32| (((*p >> shift) & 0xFF) * (256 - a) + c * a) >> 8;
    *p = 0xFF00_0000 | mix(16, c[0]) << 16 | mix(8, c[1]) << 8 | mix(0, c[2]);
}

/// What the real sky is doing, as far as ours shows it.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
enum Weather {
    Clear,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Thunder,
}

/// Reads wttr.in's description ("Light rain shower"). Snow is asked first: "snow with thunder" is snow.
fn weather_of(sky: &str) -> Weather {
    let s = sky.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|k| s.contains(k));
    if has(&["snow", "sleet", "blizzard", "ice pellets"]) {
        Weather::Snow
    } else if has(&["thunder"]) {
        Weather::Thunder
    } else if has(&["rain", "drizzle", "shower"]) {
        Weather::Rain
    } else if has(&["fog", "mist", "haze"]) {
        Weather::Fog
    } else if has(&["cloud", "overcast"]) {
        Weather::Cloudy
    } else {
        Weather::Clear
    }
}

/// `sky { rain }`: on forces rain, off shows no weather; auto asks wttr.in every half hour, as the weather card does.
/// SEIZA_STARFIELD_WEATHER="Fog" stands in for the answer, to look at a sky without waiting for it.
fn watch_weather() -> Arc<AtomicU8> {
    let mode = seiza_common::config::get("sky", "rain").unwrap_or_default();
    let fake = std::env::var("SEIZA_STARFIELD_WEATHER").ok();
    let first = match &fake {
        Some(sky) => weather_of(sky),
        None if mode == "on" => Weather::Rain,
        None => Weather::Clear,
    };
    let weather = Arc::new(AtomicU8::new(first as u8));
    if fake.is_none() && mode != "on" && mode != "off" {
        let flag = weather.clone();
        thread::spawn(move || {
            let place = seiza_common::config::url_place(&seiza_common::config::get("weather", "place").unwrap_or_default());
            let url = format!("https://wttr.in/{place}?format=%25C");
            loop {
                let out = std::process::Command::new("curl").args(["-sf", "-m", "10", &url]).output();
                let sky = out.ok().filter(|o| o.status.success());
                if let Some(o) = &sky {
                    flag.store(weather_of(&String::from_utf8_lossy(&o.stdout)) as u8, Ordering::Relaxed);
                }
                // offline: keep what was there and look again sooner
                thread::sleep(Duration::from_secs(if sky.is_some() { 1800 } else { 120 }));
            }
        });
    }
    weather
}

/// The colour laid over the night sky at one moment: at the top and bottom edge, how much of it, and how bright the stars stay.
#[derive(Clone, Copy, Debug)]
struct Daylight {
    top: [f32; 3],
    low: [f32; 3],
    top_a: f32,
    low_a: f32,
    stars: f32,
}

const fn light(top: [f32; 3], low: [f32; 3], top_a: f32, low_a: f32, stars: f32) -> Daylight {
    Daylight { top, low, top_a, low_a, stars }
}

const NIGHT: Daylight = light([0.0; 3], [0.0; 3], 0.0, 0.0, 1.0);
const DAWN: Daylight = light([0.30, 0.28, 0.48], [0.95, 0.60, 0.55], 0.30, 0.65, 0.6);
// dusky on purpose: the bar, widgets and labels are pale and need a dark sky behind them
const DAY: Daylight = light([0.20, 0.34, 0.55], [0.45, 0.60, 0.75], 0.60, 0.60, 0.35);
const SUNSET: Daylight = light([0.30, 0.18, 0.40], [0.95, 0.48, 0.25], 0.30, 0.70, 0.6);

/// The sky at `hour` (0..24): it fades between these moments, so no change is ever seen happening.
fn daylight(hour: f32) -> Daylight {
    const DAY_PLAN: [(f32, Daylight); 8] = [(0.0, NIGHT), (6.5, NIGHT), (8.0, DAWN), (10.0, DAY), (16.0, DAY), (17.5, SUNSET), (19.5, NIGHT), (24.0, NIGHT)];
    let i = DAY_PLAN.windows(2).position(|w| hour < w[1].0).unwrap_or(DAY_PLAN.len() - 2);
    let ((h0, a), (h1, b)) = (DAY_PLAN[i], DAY_PLAN[i + 1]);
    let k = ((hour - h0) / (h1 - h0)).clamp(0.0, 1.0);
    let f = |x: f32, y: f32| x + (y - x) * k;
    // a colour with no amount must not drag its neighbour towards black
    let colour = |x: [f32; 3], xa: f32, y: [f32; 3], ya: f32| {
        let (x, y) = (if xa == 0.0 { y } else { x }, if ya == 0.0 { x } else { y });
        std::array::from_fn(|i| f(x[i], y[i]))
    };
    light(colour(a.top, a.top_a, b.top, b.top_a), colour(a.low, a.low_a, b.low, b.low_a), f(a.top_a, b.top_a), f(a.low_a, b.low_a), f(a.stars, b.stars))
}

/// `sky { daylight }`: a fixed phase to look at, or None to follow the clock.
fn fixed_hour(mode: &str) -> Option<f32> {
    match mode {
        "off" => Some(0.0),
        "dawn" => Some(8.0),
        "day" => Some(12.0),
        "sunset" => Some(17.5),
        "night" => Some(23.0),
        _ => None,
    }
}

/// Lay the light over the frame, row by row from the top edge to the bottom one.
fn tint(frame: &mut [u32], w: usize, h: usize, d: Daylight) {
    if d.top_a == 0.0 && d.low_a == 0.0 {
        return;
    }
    for (y, row) in frame.chunks_exact_mut(w).take(h).enumerate() {
        let k = y as f32 / h as f32;
        let k = k * k; // the warm colours stay low, near the horizon
        let a = ((d.top_a + (d.low_a - d.top_a) * k) * 256.0) as u32;
        let c: [u32; 3] = std::array::from_fn(|i| ((d.top[i] + (d.low[i] - d.top[i]) * k) * 255.0) as u32 * a);
        for px in row {
            let mix = |shift: u32, c: u32| (((*px >> shift) & 0xFF) * (256 - a) + c) >> 8;
            *px = 0xFF00_0000 | mix(16, c[0]) << 16 | mix(8, c[1]) << 8 | mix(0, c[2]);
        }
    }
}

/// How far past the screen the nebula is painted, in pixels.
const NEBULA_MARGIN: usize = 256;

/// (depth: how much of the world's movement this layer follows, tile size in
/// sky pixels, stars per tile, base radius in pixels, brightness).
const LAYERS: [(f32, f32, u64, f32, f32); 3] = [
    (0.08, 260.0, 12, 0.9, 0.55),
    (0.22, 340.0, 8, 1.3, 0.8),
    (0.50, 460.0, 4, 1.9, 1.0),
];

fn add(px: &mut u32, c: [f32; 3], a: f32) {
    let ch = |shift: u32, v: f32| ((*px >> shift) & 0xFF).min(255) as f32 + v * a * 255.0;
    let (r, g, b) = (ch(16, c[0]), ch(8, c[1]), ch(0, c[2]));
    *px = 0xFF00_0000 | (r.min(255.0) as u32) << 16 | (g.min(255.0) as u32) << 8 | b.min(255.0) as u32;
}

/// A soft round glow's falloff, 0..=255 per pixel, worked out once per size: the big star halos cover
/// hundreds of thousands of pixels and only their strength changes between frames.
struct Halo {
    side: usize,
    mask: Vec<u8>,
}

impl Halo {
    fn new(radius: usize) -> Halo {
        let reach = radius as f32 * 2.5;
        let half = reach.ceil() as usize;
        let side = half * 2 + 1;
        let mask = (0..side * side)
            .map(|i| {
                let d = ((i % side) as f32 - half as f32).hypot((i / side) as f32 - half as f32);
                ((1.0 - d / reach).max(0.0).powi(2) * 255.0) as u8
            })
            .collect();
        Halo { side, mask }
    }

    /// Add the glow in colour `c` at strength `a`, centred on (x, y).
    #[allow(clippy::too_many_arguments)] // a pixel routine, like `glow`
    fn add(&self, frame: &mut [u32], w: usize, h: usize, x: f32, y: f32, c: [f32; 3], a: f32) {
        let lut: [[u8; 4]; 256] = std::array::from_fn(|m| {
            let v = |i: usize| (c[i] * a * m as f32) as u8;
            [v(2), v(1), v(0), 0]
        });
        let half = (self.side / 2) as i64;
        let (left, top) = (x.floor() as i64 - half, y.floor() as i64 - half);
        let (x0, x1) = (left.clamp(0, w as i64) as usize, (left + self.side as i64).clamp(0, w as i64) as usize);
        let (y0, y1) = (top.clamp(0, h as i64) as usize, (top + self.side as i64).clamp(0, h as i64) as usize);
        if x0 >= x1 {
            return;
        }
        for py in y0..y1 {
            let at = (py as i64 - top) as usize * self.side + (x0 as i64 - left) as usize;
            for (px, &m) in frame[py * w + x0..py * w + x1].iter_mut().zip(&self.mask[at..at + x1 - x0]) {
                if m > 0 {
                    let (old, add) = (px.to_le_bytes(), lut[m as usize]);
                    *px = 0xFF00_0000 | u32::from_le_bytes(std::array::from_fn(|i| old[i].saturating_add(add[i])));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)] // a pixel routine: position, size, colour and look
fn glow(frame: &mut [u32], w: usize, h: usize, x: f32, y: f32, r: f32, c: [f32; 3], a: f32, rays: bool) {
    let reach = if rays { r * 5.0 } else { r * 2.5 };
    let (x0, x1) = ((x - reach).floor().max(0.0) as usize, ((x + reach).ceil() as usize).min(w.saturating_sub(1)));
    let (y0, y1) = ((y - reach).floor().max(0.0) as usize, ((y + reach).ceil() as usize).min(h.saturating_sub(1)));
    if x1 < x0 || y1 < y0 || x < -reach || y < -reach {
        return;
    }
    for py in y0..=y1 {
        for px in x0..=x1 {
            let (dx, dy) = (px as f32 + 0.5 - x, py as f32 + 0.5 - y);
            let d = (dx * dx + dy * dy).sqrt();
            let mut k = (1.0 - d / (r * 2.5)).max(0.0).powi(2);
            if rays {
                let along = dx.abs().min(dy.abs()); // distance from the nearest axis
                k += (1.0 - along / (r * 0.6)).max(0.0) * (1.0 - d / reach).max(0.0).powi(2) * 0.8;
            }
            if k > 0.0 {
                add(&mut frame[py * w + px], c, k * a);
            }
        }
    }
}

// ---- the app --------------------------------------------------------------

struct Starfield {
    registry_state: RegistryState,
    output_state: OutputState,
    shm: Shm,
    pool: SlotPool,
    layer: LayerSurface,
    width: u32,
    height: u32,
    configured: bool,
    frame_pending: bool,
    exit: bool,
    target: Cam,
    cur: Cam,
    sky_stars: Vec<SkyStar>,
    sky_links: Vec<(usize, usize)>,
    overview: bool,
    art: Option<art::Match>, // a figure the stars currently form
    art_key: Vec<(i64, i64)>,
    art_a: f32,              // 0..1, eases in when a figure appears
    text: Text,
    shooters: Vec<Shooter>,
    next_shot: f32,
    rng: u64,
    shooting: bool, // `shooting`, `labels`, `threads`, `moon` in ~/.config/seiza/sky: each on unless switched off
    labels: bool,
    threads: bool,
    hour: Option<f32>, // a fixed time of day to draw, from `daylight`; None follows the clock
    star_light: f32,
    weather: Arc<AtomicU8>,
    sound: Option<Arc<AtomicU8>>, // what to play; only the main screen's sky makes noise
    season: Option<seiza_common::Season>,
    moon: bool,
    nebula_gain: f32, // SEIZA_STARFIELD_NEBULA or `nebula=` in ~/.config/seiza/sky: default 0.4; 1 = full colour, 0 = black sky
    bg: Vec<u32>,
    spent: Duration, // SEIZA_STARFIELD_TIMING: time spent drawing, over `frames` frames
    frames: u32,
    bg_origin: (f32, f32), // the parallax offset the nebula was made for
    bg_size: (usize, usize),
    frame: Vec<u32>,
    ground: Vec<u32>, // the nebula under the screen with daylight and season laid over it; remade when `ground_key` changes
    ground_key: Option<[i64; 6]>,
    halos: std::collections::HashMap<usize, Halo>, // by radius
    drawn_at: Instant,
    backdrop: Backdrop, // `background` in ~/.config/seiza/sky: stars, or a notebook page of dots, grid or lines
    paper: Paper,
    spacing: f32,
    sky_gen: u32,                  // bumped when the compositor sends new stars
    drawn: Option<[i64; 10]>,      // what the last still picture showed; the same again means nothing to draw
    calm: bool,                    // nothing is moving, so the timer can slow down
    saving: bool, // on battery
    battery_read: Instant,
    start: Instant,
    last: Instant,
}

impl Starfield {
    /// The nebula is painted onto a canvas a margin larger than the screen, and a pan only
    /// slides the screen over it: repainting costs tens of milliseconds, which is what made
    /// the glide into the overview choppy. Returns how far to slide, in pixels; it is repainted
    /// only when the slide would run out of margin.
    fn nebula(&mut self, wcx: f64, wcy: f64) -> (i32, i32) {
        let (w, h) = (self.width as usize, self.height as usize);
        let (bw, bh) = (w + 2 * NEBULA_MARGIN, h + 2 * NEBULA_MARGIN);
        let (ox, oy) = (wcx as f32 * 0.04, wcy as f32 * 0.04);
        let room = (NEBULA_MARGIN - 16) as f32;
        let fresh = self.bg.len() == bw * bh && self.bg_size == (w, h) && (ox - self.bg_origin.0).abs() < room && (oy - self.bg_origin.1).abs() < room;
        if fresh {
            return ((ox - self.bg_origin.0).round() as i32, (oy - self.bg_origin.1).round() as i32);
        }
        self.bg_origin = (ox, oy);
        self.bg_size = (w, h);
        let (w, h) = (bw, bh);
        // Sample at 1/6 resolution, then upscale: a nebula is soft anyway.
        const D: usize = 6;
        let (lw, lh) = (w / D + 2, h / D + 2);
        let sc = 1.0 / 650.0;
        let mut low = vec![[0f32; 3]; lw * lh];
        for ly in 0..lh {
            for lx in 0..lw {
                let (sx, sy) = ((lx * D) as f32 - NEBULA_MARGIN as f32 + ox, (ly * D) as f32 - NEBULA_MARGIN as f32 + oy);
                // gouache: warp the coordinates so edges wander, and keep the cloud edges tight and soft
                let (wx, wy) = (sx + 140.0 * (fbm(sx * sc * 0.6, sy * sc * 0.6, 3) - 0.5), sy + 140.0 * (fbm(sx * sc * 0.6 + 9.0, sy * sc * 0.6, 4) - 0.5));
                let a = smooth(0.50, 0.66, fbm(wx * sc, wy * sc, 11));
                let b = smooth(0.52, 0.70, fbm(wx * sc + 40.0, wy * sc * 1.2, 23));
                let c = smooth(0.46, 0.64, fbm(wx * sc * 0.7 - 17.0, wy * sc * 0.7, 37));
                let ember = smooth(0.62, 0.9, fbm(sx * sc * 1.4 + 90.0, sy * sc * 1.4 - 30.0, 51));
                let pal = palette();
                let mut px = pal.sky.map(|v| v * self.nebula_gain.max(1.0));
                for (col, amt) in [(pal.dust, a * 0.60), (pal.mist, b * 0.50), (pal.glow, c * 0.35), (pal.star, ember * 0.10)] {
                    for i in 0..3 {
                        px[i] += col[i] * amt * self.nebula_gain;
                    }
                }
                low[ly * lw + lx] = px;
            }
        }
        self.bg.resize(w * h, 0);
        for y in 0..h {
            let (fy, ly) = ((y % D) as f32 / D as f32, y / D);
            for x in 0..w {
                let (fx, lx) = ((x % D) as f32 / D as f32, x / D);
                let p = |dx: usize, dy: usize| low[(ly + dy) * lw + lx + dx];
                let (p00, p10, p01, p11) = (p(0, 0), p(1, 0), p(0, 1), p(1, 1));
                let mut out = 0xFF00_0000u32;
                for i in 0..3 {
                    let t = p00[i] + (p10[i] - p00[i]) * fx;
                    let bt = p01[i] + (p11[i] - p01[i]) * fx;
                    let grain = (unit(hash((y * w + x) as u64 * 3 + i as u64), 0) - 0.5) * 0.02; // paper grain, fixed to the screen
                    let v = ((t + (bt - t) * fy + grain).clamp(0.0, 1.0) * 255.0) as u32;
                    out |= v << (16 - 8 * i);
                }
                self.bg[y * w + x] = out;
            }
        }
        (0, 0)
    }

    /// Keep `ground` showing the sky under the screen. The light and the season wash go with the screen,
    /// not with the nebula, so they are laid on after the slide, and only again when something moved.
    fn ground(&mut self, wcx: f64, wcy: f64) {
        let (w, h) = (self.width as usize, self.height as usize);
        let origin = self.bg_origin;
        let size = self.bg_size;
        let (dx, dy) = self.nebula(wcx, wcy);
        let hour = self.hour.unwrap_or_else(|| {
            let now = |f| seiza_common::local_time(f).parse().unwrap_or(0.0f32);
            now(c"%H") + now(c"%M") / 60.0
        });
        let light = daylight(hour);
        self.star_light = light.stars;
        let key = [dx as i64, dy as i64, w as i64, h as i64, hour.to_bits() as i64, self.season.map_or(-1, |s| s as i64)];
        if self.ground_key == Some(key) && origin == self.bg_origin && size == self.bg_size {
            return;
        }
        self.ground_key = Some(key);
        self.ground.clear();
        let bw = w + 2 * NEBULA_MARGIN;
        for y in 0..h {
            let at = (y as i32 + dy + NEBULA_MARGIN as i32) as usize * bw + (dx + NEBULA_MARGIN as i32) as usize;
            self.ground.extend_from_slice(&self.bg[at..at + w]);
        }
        tint(&mut self.ground, w, h, light);
        if let Some(season) = self.season {
            seiza_common::draw::wash(&mut self.ground, w, season);
        }
    }

    fn stars(&mut self, wcx: f64, wcy: f64, t: f32) {
        let (w, h) = (self.width as usize, self.height as usize);
        for (li, &(depth, tile, per_tile, radius, bright)) in LAYERS.iter().enumerate() {
            let k = self.cur.zoom.powf(depth as f64) as f32; // far layers barely scale
            let (cx, cy) = (wcx as f32 * depth, wcy as f32 * depth);
            let (hx, hy) = (w as f32 / 2.0 / k + 12.0, h as f32 / 2.0 / k + 12.0);
            let (tx0, tx1) = (((cx - hx) / tile).floor() as i64, ((cx + hx) / tile).floor() as i64);
            let (ty0, ty1) = (((cy - hy) / tile).floor() as i64, ((cy + hy) / tile).floor() as i64);
            for ty in ty0..=ty1 {
                for tx in tx0..=tx1 {
                    for i in 0..per_tile {
                        let hv = hash(((tx as u64).wrapping_mul(0x9E37_79B1) ^ (ty as u64).wrapping_mul(0x85EB_CA6B)) ^ ((li as u64) << 56) ^ (i << 48));
                        let (sx, sy) = ((tx as f32 + unit(hv, 0)) * tile, (ty as f32 + unit(hv, 16)) * tile);
                        let (x, y) = ((sx - cx) * k + w as f32 / 2.0, (sy - cy) * k + h as f32 / 2.0);
                        let color = seiza_common::STAR_COLORS[(unit(hv, 32) * 5.999) as usize];
                        let size = radius * (0.6 + unit(hv, 40) * 0.9);
                        let tw = 0.65 + 0.35 * (t * (0.8 + unit(hv, 48) * 2.2) + unit(hv, 56) * std::f32::consts::TAU).sin();
                        let big = unit(hv, 24) > 0.88;
                        glow(&mut self.frame, w, h, x, y, size * if big { 1.3 } else { 1.0 }, color, bright * tw * self.star_light, big && li > 0);
                    }
                }
            }
        }
    }

    /// The workspaces, glowing where they really are (exact camera, no glide, so
    /// they line up with the overview markers). Busier stars burn brighter.
    fn seiza_stars(&mut self, t: f32) {
        let (w, h) = (self.width as usize, self.height as usize);
        let c = self.target;
        let z = c.zoom as f32;
        let mut used = Vec::new();
        for st in &self.sky_stars {
            let (x, y) = ((st.x * c.zoom - c.x) as f32, (st.y * c.zoom - c.y) as f32);
            let busy = st.windows.min(6) as f32;
            let halo = (110.0 + busy * 20.0) * z.sqrt();
            let pulse = if st.current { 0.85 + 0.15 * (t * 1.6).sin() } else { 1.0 };
            let radius = halo.round() as usize;
            used.push(radius);
            self.halos.entry(radius).or_insert_with(|| Halo::new(radius)).add(&mut self.frame, w, h, x, y, st.rgb, (0.55 + busy * 0.06) * pulse);
            glow(&mut self.frame, w, h, x, y, (5.0 + busy) * z.sqrt().max(0.6), [1.0, 1.0, 1.0], pulse, true);
        }
        self.halos.retain(|r, _| used.contains(r)); // a zoom makes a new size each frame: keep only this frame's
    }

    /// The constellation view: star names, and the art when the stars form a figure.
    fn constellation_view(&mut self, t: f32) {
        let (w, h) = (self.width as usize, self.height as usize);
        let c = self.target;
        let to_screen = |x: f64, y: f64| ((x * c.zoom - c.x) as f32, (y * c.zoom - c.y) as f32);
        let mut cv = Canvas { w, h, px: std::mem::take(&mut self.frame) };

        if let (Some(m), true) = (&self.art, self.art_a > 0.01) {
            let a = self.art_a;
            let color = if m.template == 0 { [1.0, 0.86, 0.5] } else { [0.72, 0.78, 1.0] };
            let fig = &art::templates()[m.template];
            for line in &fig.figure {
                for seg in line.windows(2) {
                    let (p0, p1) = (to_screen(m.origin.0 + seg[0].0 * m.scale, m.origin.1 + seg[0].1 * m.scale), to_screen(m.origin.0 + seg[1].0 * m.scale, m.origin.1 + seg[1].1 * m.scale));
                    let len = (p1.0 - p0.0).hypot(p1.1 - p0.1);
                    for i in 0..(len / 3.0).ceil() as usize {
                        let f = i as f32 * 3.0 / len;
                        let (x, y) = (p0.0 + (p1.0 - p0.0) * f, p0.1 + (p1.1 - p0.1) * f);
                        glow(&mut cv.px, w, h, x, y, 4.0, color, 0.16 * a, false); // soft halo
                        glow(&mut cv.px, w, h, x, y, 1.6, [1.0, 1.0, 1.0], 0.8 * a, false); // bright core
                    }
                }
            }
            for &i in &m.stars {
                let s = &self.sky_stars[i];
                let (x, y) = to_screen(s.x, s.y);
                let burst = 1.0 + 0.25 * (t * 2.0).sin();
                glow(&mut cv.px, w, h, x, y, 9.0 * burst, color, a, true);
            }
            let (cx, cy) = to_screen(m.origin.0, m.origin.1 + 0.08 * m.scale);
            let title = if m.template == 0 { "the Star" } else { "the Moon" };
            let tw = self.text.width(title);
            self.text.draw(&mut cv, cx - tw / 2.0, cy, title, [color[0], color[1], color[2], a]);
        }

        // threads between the stars of a figure: hand-inked, doubled, never straight
        for (n, &(a, b)) in self.sky_links.iter().enumerate().filter(|_| self.threads) {
            if let (Some(sa), Some(sb)) = (self.sky_stars.get(a), self.sky_stars.get(b)) {
                let (p0, p1) = (to_screen(sa.x, sa.y), to_screen(sb.x, sb.y));
                thread(&mut cv.px, w, h, p0, p1, n as u64, [0.95, 0.85, 0.55]);
            }
        }

        for st in self.sky_stars.iter().filter(|_| self.labels) {
            let (x, y) = to_screen(st.x, st.y);
            let tw = self.text.width(&st.name);
            self.text.draw(&mut cv, x - tw / 2.0, y + 36.0, &st.name, [1.0, 1.0, 1.0, if st.current { 0.95 } else { 0.6 }]);
        }
        self.frame = cv.px;
    }

    /// Tonight's moon, fixed near the top right. It covers the stars behind it.
    fn draw_moon(&mut self) {
        let (w, h) = (self.width as usize, self.height as usize);
        let phase = moon_phase(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
        let (cx, cy, r) = (w as f32 * 0.18, h as f32 * 0.18, h as f32 * 0.035);
        let lit = (1.0 - (std::f64::consts::TAU * phase).cos() as f32) / 2.0;
        glow(&mut self.frame, w, h, cx, cy, r * 1.6, [0.9, 0.9, 1.0], 0.25 * lit, false);
        for py in (cy - r - 1.0).max(0.0) as usize..=((cy + r + 1.0) as usize).min(h.saturating_sub(1)) {
            for px in (cx - r - 1.0).max(0.0) as usize..=((cx + r + 1.0) as usize).min(w.saturating_sub(1)) {
                let (dx, dy) = ((px as f32 + 0.5 - cx) / r, (py as f32 + 0.5 - cy) / r);
                let cover = (0.5 + (1.0 - (dx * dx + dy * dy).sqrt()) * r / 1.6).clamp(0.0, 1.0); // a soft rim
                if cover == 0.0 {
                    continue;
                }
                // sixteen samples over two pixels, so the shadow's edge is soft too; the dark side keeps a little earthshine
                let at = |i: i32| (i as f32 - 1.5) * 0.5 / r;
                let sun = (0..16).filter(|i| moon_lit(dx + at(i % 4), dy + at(i / 4), phase)).count() as f32 / 16.0;
                let c: [f32; 3] = std::array::from_fn(|i| [0.13, 0.13, 0.19][i] * (1.0 - sun) + [0.93, 0.91, 0.84][i] * sun);
                let under = self.frame[py * w + px];
                let mix = |shift: u32, v: f32| (((under >> shift) & 0xFF) as f32 * (1.0 - cover) + v * 255.0 * cover) as u32;
                self.frame[py * w + px] = 0xFF00_0000 | mix(16, c[0]) << 16 | mix(8, c[1]) << 8 | mix(0, c[2]);
            }
        }
    }

    fn weather(&self) -> Weather {
        use Weather::*;
        let n = self.weather.load(Ordering::Relaxed);
        [Clear, Cloudy, Fog, Rain, Snow, Thunder][n as usize]
    }

    /// A few dim clouds, each three soft ovals, crossing the upper sky behind the stars.
    fn clouds(&mut self, t: f32) {
        let (w, h) = (self.width as usize, self.height as usize);
        for i in 0..5u64 {
            let hv = hash(i ^ 0xC10D);
            let rx = w as f32 * (0.07 + unit(hv, 32) * 0.05);
            let span = w as f32 + 6.0 * rx;
            let cx = (unit(hv, 0) * span + t * (4.0 + unit(hv, 48) * 6.0)) % span - 3.0 * rx;
            let cy = h as f32 * (0.08 + unit(hv, 16) * 0.5);
            for (dx, dy, k) in [(-0.8, 0.1, 0.75), (0.0, -0.1, 1.0), (0.85, 0.15, 0.65)] {
                let (x, y, a, b) = (cx + dx * rx, cy + dy * rx, rx * k, rx * k * 0.35);
                for py in (y - b).max(0.0) as usize..((y + b).max(0.0) as usize).min(h) {
                    for px in (x - a).max(0.0) as usize..((x + a).max(0.0) as usize).min(w) {
                        let d = ((px as f32 - x) / a).powi(2) + ((py as f32 - y) / b).powi(2);
                        if d < 1.0 {
                            veil(&mut self.frame[py * w + px], CLOUD, ((1.0 - d) * 56.0) as u32);
                        }
                    }
                }
            }
        }
    }

    /// A haze over everything, thicker towards the bottom.
    fn fog(&mut self) {
        let (w, h) = (self.width as usize, self.height as usize);
        for (y, row) in self.frame.chunks_mut(w).enumerate() {
            let a = 18 + (60 * y / h.max(1)) as u32;
            row.iter_mut().for_each(|p| veil(p, CLOUD, a));
        }
    }

    /// Now and then the whole sky lifts once and fades: at most one soft flash in eleven seconds, never a strobe.
    fn lightning(&mut self, t: f32) {
        let slot = (t / 11.0) as u64;
        let since = t % 11.0 - unit(hash(slot ^ 0xB017), 0) * 9.0;
        if (0.0..0.7).contains(&since) {
            let a = (44.0 * (1.0 - since / 0.7)) as u32;
            self.frame.iter_mut().for_each(|p| veil(p, [200, 210, 255], a));
        }
    }

    /// Soft flakes drifting down, nearer ones bigger and faster. Like the rain, nothing is kept between frames.
    fn snow(&mut self, t: f32) {
        let (w, h) = (self.width as usize, self.height as usize);
        for i in 0..(w * h / 9000) as u64 {
            let hv = hash(i ^ 0x5E0F);
            let near = unit(hv, 32);
            let r = 1.4 + near * 2.4;
            let y = (unit(hv, 0) * h as f32 + t * (22.0 + near * 40.0)) % (h as f32 + 2.0 * r) - r;
            let x = (unit(hv, 16) * w as f32 + (t * (0.3 + near * 0.5) + unit(hv, 48) * 6.3).sin() * 18.0).rem_euclid(w as f32);
            for py in (y - r).max(0.0) as usize..((y + r).ceil().max(0.0) as usize).min(h) {
                for px in (x - r).max(0.0) as usize..((x + r).ceil() as usize).min(w) {
                    let cover = (r - (px as f32 + 0.5 - x).hypot(py as f32 + 0.5 - y)).clamp(0.0, 1.0);
                    add(&mut self.frame[py * w + px], [0.92, 0.95, 1.0], cover * (0.25 + near * 0.45));
                }
            }
        }
    }

    /// Petals, or leaves: each sways as it falls, spins, and flips over so it thins to an edge and widens again.
    fn tumble(&mut self, t: f32, leaves: bool) {
        let (w, h) = (self.width as usize, self.height as usize);
        for i in 0..(w * h / if leaves { 34_000 } else { 22_000 }) as u64 {
            let hv = hash(i ^ 0x1EAF);
            let near = unit(hv, 32);
            let turn = unit(hv, 48) * 6.3;
            let a = if leaves { 6.0 + near * 7.0 } else { 3.5 + near * 4.0 }; // half length
            let y = (unit(hv, 0) * h as f32 + t * (28.0 + near * 40.0)) % (h as f32 + 2.0 * a) - a;
            let sway = (t * (0.6 + near * 0.6) + turn).sin();
            let x = (unit(hv, 16) * w as f32 + t * 14.0 + sway * (24.0 + near * 30.0)).rem_euclid(w as f32);
            let (sin, cos) = (turn + sway * 0.9 + t * (near - 0.5)).sin_cos();
            let flip = (t * (1.2 + near) + turn).cos().abs().max(0.2);
            let b = a * if leaves { 0.55 } else { 0.7 } * flip; // half width
            let colour = if leaves {
                [[0.93, 0.50, 0.16], [0.82, 0.27, 0.16], [0.95, 0.72, 0.22]][(hv % 3) as usize]
            } else {
                [[1.0, 0.72, 0.82], [0.98, 0.62, 0.76], [1.0, 0.86, 0.90]][(hv % 3) as usize]
            };
            for py in (y - a).max(0.0) as usize..((y + a).ceil().max(0.0) as usize).min(h) {
                for px in (x - a).max(0.0) as usize..((x + a).ceil() as usize).min(w) {
                    let (dx, dy) = (px as f32 + 0.5 - x, py as f32 + 0.5 - y);
                    let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
                    let along = u / a;
                    let half = if leaves {
                        b * (1.0 - along * along) // pointed at both ends
                    } else if along > 0.7 && v.abs() < b * (along - 0.7) * 1.6 {
                        0.0 // the little notch in a cherry petal
                    } else {
                        b * (1.0 - along * along).max(0.0).sqrt()
                    };
                    let cover = (half - v.abs() + 0.5).clamp(0.0, 1.0) * (a - u.abs() + 0.5).clamp(0.0, 1.0);
                    if cover > 0.0 && half > 0.0 {
                        let vein = if leaves && v.abs() < 0.7 { 0.7 } else { 1.0 };
                        let p = &mut self.frame[py * w + px];
                        let k = cover * (0.55 + near * 0.4);
                        let mix = |shift: u32, c: f32| (((*p >> shift) & 0xFF) as f32 * (1.0 - k) + c * vein * 255.0 * k) as u32;
                        *p = 0xFF00_0000 | mix(16, colour[0]) << 16 | mix(8, colour[1]) << 8 | mix(0, colour[2]);
                    }
                }
            }
        }
    }

    /// Fireflies drifting up from the bottom of the screen, blinking.
    fn fireflies(&mut self, t: f32) {
        let (w, h) = (self.width as usize, self.height as usize);
        let band = h as f32 * 0.6;
        for i in 0..(w * h / 18_000) as u64 {
            let hv = hash(i ^ 0xF17E);
            let (near, turn) = (unit(hv, 32), unit(hv, 48) * 6.3);
            let up = (unit(hv, 0) * band + t * (6.0 + near * 14.0)) % band;
            let x = unit(hv, 16) * w as f32 + (t * (0.4 + near * 0.3) + turn).sin() * 40.0;
            let y = h as f32 - up + (t * 0.9 + turn).cos() * 12.0;
            let blink = 0.25 + 0.75 * (t * (0.8 + near) + turn).sin().max(0.0).powi(2); // never quite dark
            let a = blink * (1.0 - up / band * 0.8) * (0.6 + near * 0.4); // fading as they climb
            if a > 0.01 {
                glow(&mut self.frame, w, h, x, y, 3.0 + near * 3.0, [0.80, 1.0, 0.40], a * 0.8, false);
                glow(&mut self.frame, w, h, x, y, 1.0 + near, [1.0, 1.0, 0.85], a, false);
            }
        }
    }

    /// Thin slanted streaks. Each drop's place follows from its number and the time, so nothing is kept between frames.
    fn rain(&mut self, t: f32) {
        let (w, h) = (self.width as usize, self.height as usize);
        for i in 0..(w * h / 8000) as u64 {
            let hv = hash(i ^ 0x7A19);
            let near = unit(hv, 32); // nearer drops are longer, faster and brighter
            let len = 10.0 + near * 16.0;
            let y = (unit(hv, 0) * h as f32 + t * (600.0 + near * 500.0)) % (h as f32 + len) - len;
            let x = (unit(hv, 16) * w as f32 + y * 0.18).rem_euclid(w as f32);
            for step in 0..len as usize {
                let (px, py) = ((x + step as f32 * 0.18) as usize, y + step as f32);
                if px < w && py >= 0.0 && (py as usize) < h {
                    add(&mut self.frame[py as usize * w + px], [0.65, 0.75, 0.95], (0.10 + near * 0.22) * step as f32 / len);
                }
            }
        }
    }

    fn shooting_stars(&mut self, dt: f32) {
        if !self.shooting || self.saving {
            self.shooters.clear();
            return;
        }
        let (w, h) = (self.width as f32, self.height as f32);
        self.next_shot -= dt;
        if self.next_shot <= 0.0 {
            self.rng = hash(self.rng);
            let r = self.rng;
            let dir = if unit(r, 0) < 0.5 { 1.0 } else { -1.0 };
            let ang = (25.0 + unit(r, 16) * 20.0).to_radians();
            let speed = 1100.0 + unit(r, 32) * 600.0;
            self.shooters.push(Shooter {
                x: w * (0.15 + unit(r, 40) * 0.8),
                y: h * unit(r, 48) * 0.4,
                vx: dir * ang.cos() * speed,
                vy: ang.sin() * speed,
                age: 0.0,
                life: 0.7 + unit(r, 8) * 0.4,
                color: seiza_common::STAR_COLORS[(unit(r, 24) * 5.999) as usize],
            });
            self.next_shot = 2.5 + unit(hash(r), 0) * 6.0;
        }
        for s in &mut self.shooters {
            s.age += dt;
            s.x += s.vx * dt;
            s.y += s.vy * dt;
        }
        self.shooters.retain(|s| s.age < s.life);
        for s in &self.shooters {
            let fade = (std::f32::consts::PI * s.age / s.life).sin();
            const N: usize = 150;
            for i in 0..N {
                let f = i as f32 / N as f32;
                let back = i as f32 * 0.0022;
                let tail = [s.color[0] + (1.0 - s.color[0]) * (1.0 - f), s.color[1] + (1.0 - s.color[1]) * (1.0 - f), s.color[2] + (1.0 - s.color[2]) * (1.0 - f)];
                glow(&mut self.frame, self.width as usize, self.height as usize, s.x - s.vx * back, s.y - s.vy * back, 2.2 * (1.0 - f * 0.75), tail, (1.0 - f).powf(1.8) * fade * 0.85, i == 0);
            }
        }
    }

    fn tick(&mut self, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        // Glide toward the compositor's camera: its jumps become soft drifts of the sky.
        let e = 1.0 - (-dt * 9.0).exp();
        let (t, c) = (self.target, &mut self.cur);
        c.x += (t.x - c.x) * e;
        c.y += (t.y - c.y) * e;
        c.zoom = (c.zoom.ln() + (t.zoom.ln() - c.zoom.ln()) * e).exp();
        c.screen = t.screen;
        if !self.configured || self.frame_pending {
            return;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        // A notebook page does not twinkle, and on battery neither does the sky: both are pictures, drawn again only
        // when the camera, the stars, the size or (for the sky's light and moon) the minute changed.
        if self.backdrop != Backdrop::Stars || self.saving {
            let minute = if self.saving { seiza_common::local_time(c"%H%M").parse().unwrap_or(0) } else { 0 };
            let sig = [(self.cur.x * 8.0).round() as i64, (self.cur.y * 8.0).round() as i64, (self.cur.zoom * 10000.0).round() as i64, (self.target.x * 8.0).round() as i64, (self.target.y * 8.0).round() as i64, w as i64 * 100000 + h as i64, self.overview as i64, self.sky_gen as i64, self.saving as i64, minute];
            let want = if self.overview && self.art.is_some() { 1.0 } else { 0.0 };
            let settled = (self.art_a - want).abs() < 0.002 && (self.saving || !self.overview);
            if self.drawn == Some(sig) && settled && std::env::var_os("SEIZA_STARFIELD_DUMP").is_none() {
                self.calm = true;
                return;
            }
            self.drawn = Some(sig);
        }
        self.calm = false;
        self.drawn_at = now;
        let drawing = Instant::now();
        let (wcx, wcy) = ((self.cur.x + w as f64 / 2.0) / self.cur.zoom, (self.cur.y + h as f64 / 2.0) / self.cur.zoom); // the world point at this monitor's centre
        let still = self.backdrop != Backdrop::Stars;
        if still {
            paper::draw(&mut self.frame, w, h, self.cur.x as f32, self.cur.y as f32, self.cur.zoom as f32, self.spacing, self.backdrop, self.paper);
        } else {
            self.ground(wcx, wcy);
            self.frame.clear();
            self.frame.extend_from_slice(&self.ground);
        }
        let t = if self.saving { 0.0 } else { self.start.elapsed().as_secs_f32() }; // no twinkle on battery
        if !still {
            if !self.saving && self.weather() == Weather::Cloudy {
                self.clouds(t);
            }
            self.stars(wcx, wcy, t);
            if self.moon {
                self.draw_moon();
            }
        }
        if !still || self.overview {
            self.seiza_stars(if still { 0.0 } else { t });
        }
        let want = if self.overview && self.art.is_some() { 1.0 } else { 0.0 };
        self.art_a += (want - self.art_a) * (1.0 - (-dt as f32 * 2.5).exp());
        if self.overview {
            self.constellation_view(t);
        }
        if !still {
            self.shooting_stars(dt as f32);
            if !self.saving {
                let weather = self.weather();
                let wet = matches!(weather, Weather::Rain | Weather::Thunder);
                match weather {
                    Weather::Fog => self.fog(),
                    Weather::Rain => self.rain(t),
                    Weather::Thunder => {
                        self.rain(t);
                        self.lightning(t);
                    }
                    // in winter the season below already snows
                    Weather::Snow if self.season != Some(Season::Winter) => self.snow(t),
                    _ => {}
                }
                match self.season {
                    Some(Season::Spring) => self.tumble(t, false),
                    Some(Season::Summer) => self.fireflies(t),
                    Some(Season::Autumn) => self.tumble(t, true),
                    Some(Season::Winter) if !wet => self.snow(t),
                    Some(Season::Winter) | None => {}
                }
            }
        }
        if std::env::var_os("SEIZA_STARFIELD_TIMING").is_some() { // how long a frame takes to draw, averaged over 120
            self.spent += drawing.elapsed();
            self.frames += 1;
            if self.frames == 120 {
                eprintln!("seiza-starfield: {:?} to draw a frame ({}x{}, overview {})", self.spent / 120, w, h, self.overview);
                (self.spent, self.frames) = (Duration::ZERO, 0);
            }
        }

        if let Ok(path) = std::env::var("SEIZA_STARFIELD_DUMP") { // debugging aid: write a frame as PPM and quit
            if self.start.elapsed() > Duration::from_millis(1400) {
                let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
                ppm.extend(self.frame.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
                std::fs::write(path, ppm).unwrap();
                self.exit = true;
                return;
            }
        }
        let (buffer, canvas) = self
            .pool
            .create_buffer(w as i32, h as i32, w as i32 * 4, wl_shm::Format::Argb8888)
            .expect("create buffer");
        // shortcut: assumes a little-endian host, which Argb8888 in memory then matches.
        let bytes = unsafe { std::slice::from_raw_parts(self.frame.as_ptr() as *const u8, self.frame.len() * 4) };
        canvas[..bytes.len()].copy_from_slice(bytes);
        let surface = self.layer.wl_surface();
        surface.damage_buffer(0, 0, w as i32, h as i32);
        surface.frame(qh, FrameCallbackData(surface.clone()));
        buffer.attach_to(surface).expect("buffer attach");
        self.layer.commit();
        self.frame_pending = true;
    }
}

impl CompositorHandler for Starfield {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Starfield {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Starfield {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.exit = true;
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        self.width = c.new_size.0.max(1);
        self.height = c.new_size.1.max(1);
        self.configured = true;
    }
}

impl ShmHandler for Starfield {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(Starfield);

impl ProvidesRegistryState for Starfield {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

smithay_client_toolkit::delegate_dispatch2!(Starfield);

fn main() {
    let conn = Connection::connect_to_env().expect("no Wayland compositor to connect to");
    let (globals, event_queue) = registry_queue_init(&conn).unwrap();
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor missing");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("compositor has no layer-shell");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm missing");

    // `--on NAME`: the starfield for a monitor plugged in later, which the compositor starts and
    // which follows that monitor's own camera.
    let args: Vec<String> = std::env::args().collect();
    let arg = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1));
    let on = arg("--on").cloned();
    let namespace = match arg("--on") { Some(name) => format!("seiza-starfield@{name}"), None => "seiza-starfield".into() };
    let layer = layer_shell.create_layer_surface(&qh, compositor.create_surface(&qh), Layer::Background, Some(namespace), None);
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1); // fill the whole output, ignoring bars
    layer.set_size(0, 0);
    layer.commit();

    let cam = Cam { x: 0.0, y: 0.0, zoom: 1.0, screen: (1920.0, 1080.0) };
    let mut app = Starfield {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        pool: SlotPool::new(4096, &shm).expect("shm pool"),
        shm,
        layer,
        width: 1,
        height: 1,
        configured: false,
        frame_pending: false,
        exit: false,
        target: cam,
        cur: cam,
        sky_stars: Vec::new(),
        sky_links: Vec::new(),
        overview: false,
        art: None,
        art_key: Vec::new(),
        art_a: 0.0,
        text: Text::new(shared_font(), 17.0),
        shooters: Vec::new(),
        next_shot: 1.0,
        rng: 0x5E12A,
        shooting: seiza_common::config::flag("sky", "shooting", true),
        labels: seiza_common::config::flag("sky", "labels", true),
        threads: seiza_common::config::flag("sky", "threads", true),
        hour: fixed_hour(&seiza_common::config::get("sky", "daylight").unwrap_or_default()),
        star_light: 1.0,
        weather: watch_weather(),
        sound: on.is_none().then(sound::start),
        season: seiza_common::season().map(|s| s.0),
        moon: seiza_common::config::flag("sky", "moon", true),
        nebula_gain: std::env::var("SEIZA_STARFIELD_NEBULA").ok().or_else(|| seiza_common::config::get("sky", "nebula")).and_then(|v| v.parse().ok()).unwrap_or(0.4),
        bg: Vec::new(),
        spent: Duration::ZERO,
        frames: 0,
        bg_origin: (0.0, 0.0),
        bg_size: (0, 0),
        frame: Vec::new(),
        ground: Vec::new(),
        ground_key: None,
        halos: Default::default(),
        drawn_at: Instant::now(),
        backdrop: Backdrop::parse(&seiza_common::config::get("sky", "background").unwrap_or_default()),
        paper: {
            let pal = palette();
            let custom = seiza_common::config::get("sky", "paper_color").and_then(|c| hex(&c));
            Paper::new(&seiza_common::config::get("sky", "paper").unwrap_or_default(), custom, pal.sky, pal.text)
        },
        spacing: seiza_common::config::get("sky", "spacing").and_then(|v| v.trim().parse().ok()).unwrap_or(32.0),
        sky_gen: 0,
        drawn: None,
        calm: false,
        saving: seiza_common::sys::on_battery(),
        battery_read: Instant::now(),
        start: Instant::now(),
        last: Instant::now(),
    };

    let mut event_loop: EventLoop<Starfield> = EventLoop::try_new().unwrap();
    let handle = event_loop.handle();
    WaylandSource::new(conn, event_queue).insert(handle.clone()).unwrap();

    let (tx, rx) = channel::channel();
    thread::spawn(move || read_state(tx, on));
    let qh_rx = qh.clone();
    handle
        .insert_source(rx, move |ev, _, app: &mut Starfield| {
            if let channel::Event::Msg(m) = ev {
                app.target = m.cam; // this monitor's own camera
                app.overview = m.overview;
                app.sky_stars = m.stars;
                app.sky_gen = app.sky_gen.wrapping_add(1);
                app.calm = false;
                app.sky_links = m.links;
                // Look for a figure only when a star has actually moved.
                let key: Vec<(i64, i64)> = app.sky_stars.iter().map(|s| (s.x as i64, s.y as i64)).collect();
                if key != app.art_key {
                    let pos: Vec<(f64, f64)> = key.iter().map(|&(x, y)| (x as f64, y as f64)).collect();
                    app.art = art::find(&pos);
                    app.art_key = key;
                }
                if app.backdrop != Backdrop::Stars {
                    app.tick(&qh_rx); // draw at once; the slow timer would make a pan start late
                }
            }
        })
        .unwrap();
    handle
        .insert_source(Timer::from_duration(FRAME), move |_, _, app| {
            if app.battery_read.elapsed() >= BATTERY_CHECK {
                app.battery_read = Instant::now();
                app.saving = seiza_common::sys::on_battery();
                app.season = seiza_common::season().map(|s| s.0); // the date moves on, and settings change
                if let Some(sound) = &app.sound {
                    let hour = app.hour.unwrap_or_else(|| seiza_common::local_time(c"%H").parse().unwrap_or(0.0));
                    let weather = app.weather();
                    let wet = matches!(weather, Weather::Rain | Weather::Thunder);
                    let clear_summer = weather == Weather::Clear && app.season == Some(Season::Summer);
                    sound.store(sound::pick(wet, clear_summer, hour, app.saving), Ordering::Relaxed);
                }
            }
            let started = Instant::now();
            let moving = |app: &Starfield| {
                let (c, t) = (app.cur, app.target);
                (c.x - t.x).abs() > 0.5 || (c.y - t.y).abs() > 0.5 || (c.zoom - t.zoom).abs() > 0.001
            };
            let camera = |app: &Starfield| app.overview || moving(app);
            // meteors, rain and the season's snow, petals, leaves or fireflies stutter at the slow rate
            let weather = !app.shooters.is_empty() || app.season.is_some() || matches!(app.weather(), Weather::Rain | Weather::Thunder | Weather::Snow);
            if skip(app.calm, app.saving, camera(app) || weather, app.drawn_at.elapsed()) {
                return TimeoutAction::ToDuration(FRAME);
            }
            app.tick(&qh);
            // the time spent drawing is part of the wait, not on top of it
            TimeoutAction::ToDuration(frame_delay(app.calm, app.saving, moving(app)).saturating_sub(started.elapsed()))
        })
        .unwrap();

    let signal = event_loop.get_signal();
    event_loop
        .run(None, &mut app, |app| {
            if app.exit {
                signal.stop();
            }
        })
        .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_moon_follows_the_calendar() {
        assert!((moon_phase(1_798_075_680) - 0.5).abs() < 0.03, "full moon of 2026-12-24");
        assert!(moon_lit(0.0, 0.0, 0.5) && moon_lit(-0.9, 0.0, 0.5) && moon_lit(0.9, 0.0, 0.5));
        assert!(!moon_lit(0.9, 0.0, 0.01) || !moon_lit(0.0, 0.0, 0.01), "new is dark");
        assert!(moon_lit(0.5, 0.0, 0.25) && !moon_lit(-0.5, 0.0, 0.25), "first quarter: right half");
    }

    #[test]
    fn the_weather_is_read_from_the_description() {
        use Weather::*;
        for (kind, skies) in [
            (Rain, &["Light rain", "Patchy rain nearby", "Light drizzle", "Heavy rain shower"][..]),
            (Snow, &["Light snow showers", "Light sleet", "Blizzard", "Moderate or heavy snow with thunder"]),
            (Thunder, &["Thundery outbreaks possible", "Patchy light rain with thunder"]),
            (Fog, &["Fog", "Mist", "Freezing fog"]),
            (Cloudy, &["Partly cloudy", "Cloudy", "Overcast"]),
            (Clear, &["Sunny", "Clear", ""]),
        ] {
            for sky in skies {
                assert_eq!(weather_of(sky), kind, "{sky}");
            }
        }
    }

    #[test]
    fn the_sky_follows_the_clock() {
        for h in [0.0, 3.0, 6.5, 19.5, 23.9] {
            let d = daylight(h);
            assert!(d.top_a == 0.0 && d.low_a == 0.0 && d.stars == 1.0, "night at {h}");
        }
        assert!(daylight(12.0).stars < 0.5);
        assert!(daylight(17.5).low[0] > daylight(17.5).low[2], "sunset is warm");
        let half = daylight(7.25); // half way into dawn: its own colour, only fainter
        assert_eq!(half.low, DAWN.low);
        assert!(half.low_a > 0.0 && half.low_a < DAWN.low_a);
        let mut px = vec![0xFF00_0000u32; 4];
        tint(&mut px, 2, 2, NIGHT);
        assert_eq!(px, vec![0xFF00_0000; 4]);
    }

    #[test]
    fn a_still_sky_draws_every_other_wake() {
        assert!(skip(false, false, false, FRAME));
        assert!(!skip(false, false, false, FRAME * 2));
        assert!(!skip(false, false, true, FRAME), "moving, overview, meteor or weather");
        assert!(!skip(false, true, false, FRAME) && !skip(true, false, false, FRAME), "those waits are set elsewhere");
    }

    #[test]
    fn a_cached_halo_looks_like_a_drawn_one() {
        let (w, h) = (120, 90);
        for (x, y) in [(60.0, 45.0), (3.0, 88.0), (-20.0, 10.0), (500.0, 10.0)] {
            let mut want = vec![0xFF10_2030u32; w * h];
            let mut got = want.clone();
            glow(&mut want, w, h, x + 0.5, y + 0.5, 20.0, [1.0, 0.8, 0.4], 0.6, false);
            Halo::new(20).add(&mut got, w, h, x, y, [1.0, 0.8, 0.4], 0.6);
            let off = want.iter().zip(&got).flat_map(|(a, b)| a.to_le_bytes().into_iter().zip(b.to_le_bytes())).map(|(a, b)| a.abs_diff(b)).max();
            assert!(off <= Some(2), "{off:?} at {x},{y}");
        }
    }

    #[test]
    fn the_wait_between_frames() {
        assert_eq!(frame_delay(false, false, false), FRAME);
        assert_eq!(frame_delay(false, false, true), GLIDING);
        assert_eq!(frame_delay(true, false, false), CALM);
        for (calm, moving) in [(false, false), (false, true), (true, false)] {
            assert_eq!(frame_delay(calm, true, moving), FRAME, "battery: no faster, and not late to start");
        }
    }
}
