//! seiza-bar: a top bar for Seiza, as three floating islands: the mode star, the clock and what is playing
//! on the left; one star per star of the sky in the middle (click or Super+1..9 to fly there; the bright one
//! is where you are; pointing at one names it); the PC status, sound, battery and network on the right.
mod menu;
mod tray;

use std::{process::Command, sync::{Arc, Mutex, mpsc, atomic::{AtomicBool, Ordering::Relaxed}}, thread, time::{Duration, Instant}};

use seiza_common::{
    local_time,
    sys::{read_battery, read_cpu_counters, read_load, read_ram_pct, read_temp},
    palette::{LOW_RED, palette, rgba},
    draw::{shared_font, Canvas, Rgba, Text},
    State,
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
            protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
            Connection, QueueHandle,
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{Anchor, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};

const ISLAND_H: u32 = 38;
const TIP_H: u32 = 30; // room under the islands for the name of the star the pointer is on
const SURF_H: u32 = ISLAND_H + TIP_H;
const HIDDEN_H: u32 = 6; // autohide: the strip that still feels the pointer
const STAR_PITCH: f32 = 34.0;
const HIDE_AFTER: Duration = Duration::from_millis(600);
const FONT_PX: f32 = 15.0;
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const MENU_TOP: f32 = 8.0 + ISLAND_H as f32 + 4.0; // just under the bar
const TICK: Duration = Duration::from_millis(250);

/// The time line of `upower -i`, as the bar words it. None while upower has no estimate (full, or just unplugged).
fn time_left(upower: &str) -> Option<String> {
    let (value, what) = upower.lines().find_map(|l| {
        let l = l.trim();
        l.strip_prefix("time to empty:").map(|v| (v, "left")).or_else(|| l.strip_prefix("time to full:").map(|v| (v, "to full")))
    })?;
    let (n, unit) = value.trim().split_once(' ')?;
    let n: f32 = n.parse().ok()?;
    let mins = (if unit == "hours" { n * 60.0 } else { n }).round() as u32;
    Some(match mins / 60 {
        0 => format!("{mins}m {what}"),
        h => format!("{h}h {}m {what}", mins % 60),
    })
}

/// Asks upower, which keeps the history an estimate needs (some laptops do not report their draw in /sys).
fn estimate() -> String {
    let out = Command::new("upower").args(["-i", "/org/freedesktop/UPower/devices/DisplayDevice"]).env("LC_ALL", "C").output();
    out.ok().and_then(|o| time_left(&String::from_utf8_lossy(&o.stdout))).unwrap_or_else(|| "no estimate".into())
}

fn date_text() -> String {
    local_time(c"%a %d %b")
}

fn time_text() -> String {
    local_time(seiza_common::clock_fmt())
}

// ---- volume, PC status ------------------------------------------------------

/// (percent, muted) of the default output, via PipeWire's wpctl.
fn read_volume(target: &str) -> Option<(u32, bool)> {
    let out = Command::new("wpctl").args(["get-volume", target]).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?; // "Volume: 0.67" or "Volume: 0.67 [MUTED]"
    let v: f32 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(((v * 100.0).round() as u32, text.contains("MUTED")))
}

/// What a click on a part of the bar does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Goto(usize), // fly to star N (0-based)
    Media,       // play / pause
    Shot,
    Mic,
    Panel,
}

/// "Playing\tartist - title" from playerctl, if some player is open. Paused players still show, dimmed.
fn read_media() -> Option<(bool, String)> {
    let out = Command::new("playerctl").args(["metadata", "--format", "{{status}}\t{{artist}} - {{title}}"]).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let (status, what) = text.trim().split_once('\t')?;
    let what = what.trim_start_matches(" - ");
    (!what.is_empty() && status != "Stopped").then(|| (status == "Playing", what.to_string()))
}

/// "eth", "wifi" or "off": the first connected device, from `nmcli`.
fn read_net() -> &'static str {
    let out = Command::new("nmcli").args(["-t", "-f", "TYPE,STATE", "device"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    if out.contains("ethernet:connected") { "eth" } else if out.contains("wifi:connected") { "wifi" } else { "off" }
}

fn read_bt() -> bool {
    Command::new("bluetoothctl").arg("show").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("Powered: yes"))
}

/// What the bar learns by running programs. They take a few ms each, so a worker thread reads them
/// and the bar only looks at the latest result; run on the bar's own thread they stalled its animations every poll.
#[derive(Clone)]
struct Polled {
    volume: Option<(u32, bool)>,
    mic: Option<(u32, bool)>,
    media: Option<(bool, String)>,
    net: &'static str,
    bt: bool,
    unread: usize, // notifications the panel has not shown yet
}

// Waits on a thread so a finished program does not stay behind as a zombie.
fn launch(cmd: &mut Command) {
    if let Ok(mut child) = cmd.spawn() {
        thread::spawn(move || child.wait());
    }
}

/// Something to read again now.
#[derive(Clone, Copy, PartialEq)]
enum Poke {
    All, // a click: anything may have changed
    Audio,
    Media,
}

/// A `pactl subscribe` line about a device or the default one. Not streams, and not the clients that
/// come and go with every `wpctl` we run ourselves.
fn audio_event(line: &str) -> bool {
    [" on sink #", " on source #", " on server"].iter().any(|k| line.contains(k))
}

/// Whether a reading is due: every 2 s, or only as a safety net while an event stream is telling us of changes.
fn stale(read: Option<Instant>, live: bool) -> bool {
    read.is_none_or(|t| t.elapsed() >= Duration::from_secs(if live { 30 } else { 2 }))
}

/// Reads when an event stream or a click pokes it; returns the poke end.
fn spawn_poller(cell: Arc<Mutex<Option<Polled>>>, fresh: channel::Sender<()>) -> mpsc::Sender<Poke> {
    static AUDIO_LIVE: AtomicBool = AtomicBool::new(false);
    static MEDIA_LIVE: AtomicBool = AtomicBool::new(false);
    let (poke, poked) = mpsc::channel::<Poke>();
    let mut pactl = Command::new("pactl");
    pactl.arg("subscribe").env("LC_ALL", "C");
    let tx = poke.clone();
    seiza_common::sys::follow(pactl, &AUDIO_LIVE, move |l| {
        if audio_event(l) {
            let _ = tx.send(Poke::Audio);
        }
    });
    let mut playerctl = Command::new("playerctl");
    playerctl.args(["-a", "metadata", "--follow", "--format", "{{playerName}}\t{{status}}\t{{artist}}\t{{title}}"]);
    let tx = poke.clone();
    seiza_common::sys::follow(playerctl, &MEDIA_LIVE, move |_| {
        let _ = tx.send(Poke::Media);
    });
    thread::spawn(move || {
        let (mut volume, mut mic, mut media, mut net, mut bt) = (None, None, None, "", false);
        let (mut audio_at, mut media_at, mut net_at) = (None::<Instant>, None::<Instant>, None::<Instant>);
        loop {
            if net_at.is_none_or(|t| t.elapsed() >= Duration::from_secs(10)) { // network and bluetooth hardly change
                (net, bt, net_at) = (read_net(), read_bt(), Some(Instant::now()));
            }
            if stale(audio_at, AUDIO_LIVE.load(Relaxed)) {
                (volume, mic) = (read_volume("@DEFAULT_AUDIO_SINK@"), read_volume("@DEFAULT_AUDIO_SOURCE@"));
                audio_at = Some(Instant::now());
            }
            if stale(media_at, MEDIA_LIVE.load(Relaxed)) {
                (media, media_at) = (read_media(), Some(Instant::now()));
            }
            *cell.lock().unwrap() = Some(Polled { volume, mic, media: media.clone(), net, bt, unread: seiza_common::notes::unread() });
            let _ = fresh.send(());
            match poked.recv_timeout(Duration::from_secs(2)) {
                Ok(first) => {
                    thread::sleep(Duration::from_millis(80)); // let the wpctl that caused the poke finish, and a burst arrive
                    for p in std::iter::once(first).chain(poked.try_iter()) {
                        match p {
                            Poke::All => (audio_at, media_at, net_at) = (None, None, None), // network and bluetooth too: the click may be about them
                            Poke::Audio => audio_at = None,
                            Poke::Media => media_at = None,
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    poke
}

/// The parts of a state the bar draws.
fn shows(s: &seiza_common::State) -> (&str, &str, &str, bool, &[seiza_common::Star]) {
    (&s.constellation, &s.layout, &s.current, s.overview, &s.stars)
}

/// Cut `s` to fit `max` pixels, with an ellipsis.
fn clip(t: &mut Text, s: &str, max: f32) -> String {
    let mut out = s.to_string();
    if t.width(&out) <= max {
        return out;
    }
    while !out.is_empty() && t.width(&out) + 10.0 > max {
        out.pop();
    }
    out.trim_end().to_string() + "…"
}

/// Run a wpctl subcommand without making the bar wait for it.
fn wpctl(args: &'static [&'static str]) {
    thread::spawn(move || {
        let _ = Command::new("wpctl").args(args).status();
    });
}

/// Right click on the network icon: the Wi-Fi radio on or off. Not on a cable, where it would change nothing you see.
fn toggle_wifi(poke: mpsc::Sender<Poke>) {
    thread::spawn(move || {
        let on = Command::new("nmcli").args(["radio", "wifi"]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "enabled");
        let _ = Command::new("nmcli").args(["radio", "wifi", if on { "off" } else { "on" }]).status();
        let _ = poke.send(Poke::All);
    });
}

fn toggle_bluetooth(on: bool, poke: mpsc::Sender<Poke>) {
    thread::spawn(move || {
        let _ = Command::new("bluetoothctl").args(["power", if on { "off" } else { "on" }]).status();
        let _ = poke.send(Poke::All);
    });
}

/// A tray menu on show: a clear surface over the whole screen, so a click anywhere else closes it.
struct Popup {
    layer: LayerSurface,
    menu: menu::Menu,
    size: (u32, u32), // 0 until configured
}

/// Where a star's name goes: (x, width) of its pill, centred under the star but kept on the bar.
fn tip_box(star_x: f32, text_w: f32, bar_w: f32) -> (f32, f32) {
    let w = text_w + 24.0;
    ((star_x - w / 2.0).clamp(0.0, (bar_w - w).max(0.0)), w)
}

/// Where the island of stars starts: centred, unless an island beside it is in the way.
// shortcut: under about 950 logical pixels the sides still meet the stars; drop more modules if such a screen appears.
fn mid_x(bar_w: f32, span: f32, left_end: f32, right_start: f32) -> f32 {
    ((bar_w - span) / 2.0).min(right_start - 10.0 - span).max(left_end + 10.0)
}

// ---- the app ----------------------------------------------------------------

/// Which modules of the bar are shown: `date`, `stats`, `volume`, `battery` in ~/.config/seiza/bar, each on unless switched off.
struct Modules {
    date: bool,
    stats: bool,
    volume: bool,
    battery: bool,
    autohide: bool,
    dots: bool,    // one dot per star in the middle
    media: bool,   // now playing
    quick: bool,   // screenshot and microphone buttons
    net: bool,     // network and bluetooth
    weather: bool, // the temperature (asks wttr.in, so off unless you turn it on)
}

impl Modules {
    fn load() -> Modules {
        let on = |k| seiza_common::config::flag("bar", k, true);
        Modules { date: on("date"), stats: on("stats"), volume: on("volume"), battery: on("battery"), autohide: seiza_common::config::flag("bar", "autohide", false), dots: on("dots"), media: on("media"), quick: on("quick"), net: on("net"), weather: seiza_common::config::flag("bar", "weather", false) }
    }
}

struct Bar {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    pool: SlotPool,
    layer: LayerSurface,
    compositor: CompositorState,
    pointer: Option<wl_pointer::WlPointer>,
    width: u32,
    configured: bool,
    hidden: bool,                // autohide: only a thin strip at the top edge is left
    left_at: Option<Instant>,    // when the pointer left the shown bar
    frame_pending: bool,
    dirty: bool,
    exit: bool,
    state: Option<State>,
    clock: String,
    text: Text,
    hits: Vec<(f32, f32, Act)>, // x range of each clickable part
    battery: Option<(u32, bool)>,
    batt_hit: (f32, f32), // hovering it adds the time estimate
    batt_time: Option<String>, // that estimate, while the pointer is on it
    volume: Option<(u32, bool)>,
    last_poll: Option<Instant>,
    unread: usize, // notifications the panel has not shown yet: a dot on the network icons, which open it
    polled: Arc<Mutex<Option<Polled>>>, // the worker's latest reading
    poke: mpsc::Sender<Poke>,             // read again now
    vol_hit: (f32, f32), // x range of the volume widget: scroll changes it, click mutes
    mode_hit: (f32, f32), // the mode icon: opens the constellation view
    hover_star: Option<usize>, // the star the pointer is on, to name it
    star_x: Vec<f32>,          // where each star is drawn
    tray: Option<tray::Tray>,
    tray_hits: Vec<(f32, f32)>, // x range of each tray icon
    net_hit: (f32, f32),        // x ranges a right click toggles
    bt_hit: (f32, f32),
    popup: Option<Popup>,
    menus: channel::Sender<menu::Menu>,
    output: Option<wl_output::WlOutput>, // the screen the bar is on, so a menu opens on the same one
    cpu: Option<u32>,
    cpu_prev: Option<(u64, u64)>,
    show: Modules, // which modules the settings page switched on
    ram: Option<u32>,
    temp: Option<u32>,
    load: Option<f32>,
    media: Option<(bool, String)>,
    mic: Option<(u32, bool)>,
    net: &'static str,
    bt: bool,
    weather: std::sync::Arc<std::sync::Mutex<String>>,
}

impl Bar {
    /// A short vertical line between two groups inside an island.
    fn divider(cv: &mut Canvas, x: f32) {
        cv.round_rect(x, (ISLAND_H as f32 - 16.0) / 2.0, 1.0, 16.0, 0.5, rgba(palette().text, 0.16));
    }

    /// An island: a rounded capsule with a hairline edge, `w` wide from `x`.
    fn island(cv: &mut Canvas, x: f32, w: f32) {
        let (p, h) = (palette(), ISLAND_H as f32);
        cv.round_rect(x, 0.0, w, h, h / 2.0, rgba(p.text, 0.11));
        cv.round_rect(x + 1.0, 1.0, w - 2.0, h - 2.0, h / 2.0 - 1.0, rgba(p.panel, 0.88));
    }

    /// A clickable stretch of an island: remember it as one hit.
    fn hit(&mut self, x: f32, w: f32, a: Act) {
        self.hits.push((x, x + w, a));
    }

    fn render(&mut self) -> Canvas {
        let (w, h) = (self.width as usize, SURF_H as usize);
        let blank = || Canvas { w, h, px: vec![0; w * h] };
        let mut cv = blank();
        self.hits.clear();
        let cy = ISLAND_H as f32 / 2.0;
        let base = cy + FONT_PX * 0.33;
        let p = palette();
        let ink: Rgba = rgba(p.text, 1.0);
        let dim: Rgba = rgba(p.text, 0.62);
        let accent: Rgba = rgba(p.star, 1.0);

        let Some(st) = self.state.clone() else {
            let tw = self.text.width("waiting for seiza...");
            Self::island(&mut cv, 0.0, tw + 32.0);
            self.text.draw(&mut cv, 16.0, base, "waiting for seiza...", dim);
            return cv;
        };

        // left island: the mode star, the date and time, what is playing
        let mut lc = blank();
        let mut x = 14.0;
        if st.constellation == "chill" {
            lc.crescent(x + 8.0, cy, 8.0, rgba(p.pink, 1.0));
        } else {
            lc.sparkle(x + 8.0, cy, 9.5, rgba(p.pink, 1.0));
        }
        x += 16.0 + 12.0;
        self.mode_hit = (0.0, x + 6.0);
        Self::divider(&mut lc, x);
        x += 13.0;
        let (date, time) = (if self.show.date { date_text() } else { String::new() }, time_text());
        if !date.is_empty() {
            x = self.text.draw(&mut lc, x, base, &date, ink) + 9.0;
        }
        x = self.text.draw(&mut lc, x, base, &time, if date.is_empty() { ink } else { dim });
        if let Some((playing, what)) = self.media.clone().filter(|_| self.show.media) {
            x += 12.0;
            Self::divider(&mut lc, x);
            let start = x;
            x += 13.0;
            // on a narrow screen the title gives up room, so the stars and the right side keep theirs
            let span = if self.show.dots { st.stars.len().min(12) as f32 * STAR_PITCH + 12.0 } else { 0.0 };
            let what = clip(&mut self.text, &what, ((w as f32 - span) / 2.0 - x - 44.0).clamp(60.0, 240.0));
            lc.icon_note(x + 7.0, cy, 7.5, if playing { accent } else { dim });
            x = self.text.draw(&mut lc, x + 20.0, base, &what, if playing { ink } else { dim });
            self.hit(start, x + 14.0 - start, Act::Media);
        }
        Self::island(&mut cv, 0.0, x + 14.0);
        cv.over(&lc, 0, 0);
        let left_end = x + 14.0;
        let dots = if self.show.dots { st.stars.len().min(12) } else { 0 };
        let span = dots as f32 * STAR_PITCH + 12.0;

        // right island, from the edge inward: tray, network, quick buttons, battery, sound, weather, status
        let mut rc = blank();
        let mut rx = w as f32 - 14.0;
        let mut any = false;
        let seg = |rx: &mut f32, any: &mut bool, rc: &mut Canvas, sw: f32| -> f32 {
            if *any {
                *rx -= 12.0;
                Self::divider(rc, *rx);
                *rx -= 13.0;
            }
            *any = true;
            *rx -= sw;
            *rx
        };
        self.tray_hits.clear();
        (self.net_hit, self.bt_hit, self.batt_hit) = ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
        let icons = self.tray.as_ref().map(|t| t.items.lock().unwrap().clone()).unwrap_or_default();
        if !icons.is_empty() {
            let tw = icons.len() as f32 * (tray::ICON as f32 + 6.0) - 6.0;
            let x = seg(&mut rx, &mut any, &mut rc, tw);
            for (i, it) in icons.iter().enumerate() {
                let ix = x + i as f32 * (tray::ICON as f32 + 6.0);
                self.tray_hits.push((ix - 3.0, ix + tray::ICON as f32 + 3.0));
                if it.px.is_empty() { // no icon found: a disc with the app's first letter
                    rc.round_rect(ix, cy - 9.0, 18.0, 18.0, 9.0, rgba(p.text, 0.3));
                    let letter = it.label.chars().next().unwrap_or('?').to_uppercase().to_string();
                    let lw = self.text.width(&letter);
                    self.text.draw(&mut rc, ix + (18.0 - lw) / 2.0, base, &letter, ink);
                    continue;
                }
                for (j, &px) in it.px.iter().enumerate() { // premultiplied source-over
                    let (px_x, px_y) = (ix as usize + j % tray::ICON, (cy - 9.0) as usize + j / tray::ICON);
                    let d = &mut rc.px[px_y * rc.w + px_x];
                    let inv = 255 - (px >> 24);
                    let ch = |s: u32| ((px >> s & 255) + (*d >> s & 255) * inv / 255).min(255) << s;
                    *d = ch(24) | ch(16) | ch(8) | ch(0);
                }
            }
        }
        if self.show.net {
            let x = seg(&mut rx, &mut any, &mut rc, 40.0);
            let off = rgba(p.text, 0.3);
            match self.net {
                "eth" => rc.icon_ethernet(x + 8.0, cy, 8.0, ink),
                "wifi" => rc.icon_wifi(x + 8.0, cy - 1.0, 7.0, ink),
                _ => rc.icon_wifi(x + 8.0, cy - 1.0, 7.0, off),
            }
            rc.icon_bluetooth(x + 32.0, cy, 8.0, if self.bt { accent } else { off });
            if self.unread > 0 {
                rc.round_rect(x + 39.0, cy - 15.0, 7.0, 7.0, 3.5, accent); // something new in the panel
            }
            self.hit(x - 12.0, 64.0, Act::Panel);
            (self.net_hit, self.bt_hit) = ((x - 12.0, x + 20.0), (x + 20.0, x + 52.0));
        }
        if !st.layout.is_empty() {
            let x = seg(&mut rx, &mut any, &mut rc, self.text.width(&st.layout));
            self.text.draw(&mut rc, x, base, &st.layout, ink);
        }
        if self.show.quick {
            let x = seg(&mut rx, &mut any, &mut rc, 42.0);
            rc.icon_frame(x + 8.0, cy, 7.5, ink);
            self.hit(x - 12.0, 32.0, Act::Shot);
            let muted = self.mic.is_none_or(|(_, m)| m);
            rc.icon_mic(x + 34.0, cy, 7.5, muted, if muted { rgba(p.text, 0.35) } else { accent });
            self.hit(x + 20.0, 34.0, Act::Mic);
        }
        if let Some((pct, charging)) = self.battery.filter(|_| self.show.battery) {
            let label = match &self.batt_time {
                Some(time) => format!("{pct}% · {time}"),
                None => format!("{pct}%"),
            };
            let bw = 28.0 + 8.0 + self.text.width(&label);
            let x = seg(&mut rx, &mut any, &mut rc, bw);
            self.batt_hit = (x - 12.0, x + bw + 12.0);
            let fill: Rgba = if charging { rgba(p.ice, 1.0) } else if pct <= 20 { rgba(LOW_RED, 1.0) } else { accent };
            rc.round_rect(x, cy - 6.0, 22.0, 12.0, 3.0, rgba(p.text, 0.6)); // shell
            rc.round_rect(x + 1.5, cy - 4.5, 19.0, 9.0, 2.0, rgba(p.panel, 1.0));
            rc.round_rect(x + 22.0, cy - 2.5, 2.0, 5.0, 1.0, rgba(p.text, 0.6)); // nub
            rc.round_rect(x + 2.5, cy - 3.5, (17.0 * pct as f32 / 100.0).max(1.0), 7.0, 1.5, fill);
            self.text.draw(&mut rc, x + 32.0, base, &label, if pct <= 20 && !charging { fill } else { ink });
        }
        self.vol_hit = (0.0, 0.0);
        if let Some((pct, muted)) = self.volume.filter(|_| self.show.volume) {
            let label = if muted { "muted".to_string() } else { format!("{pct}") };
            let vw = 18.0 + 8.0 + self.text.width(&label);
            let x = seg(&mut rx, &mut any, &mut rc, vw);
            rc.icon_speaker(x + 7.0, cy, 8.5, pct as f32 / 100.0 * 3.0, muted, if muted { rgba(p.text, 0.4) } else { ink });
            self.text.draw(&mut rc, x + 26.0, base, &label, if muted { dim } else { ink });
            self.vol_hit = (x - 12.0, x + vw + 12.0);
        }
        let temp = self.weather.lock().unwrap().clone();
        if self.show.weather && !temp.is_empty() {
            let x = seg(&mut rx, &mut any, &mut rc, self.text.width(&temp));
            self.text.draw(&mut rc, x, base, &temp, ink);
        }
        let mut stats = Vec::new();
        if self.show.stats {
            if let Some(c) = self.cpu { stats.push((format!("cpu {c}%"), ink)); }
            if let Some(r) = self.ram { stats.push((format!("ram {r}%"), ink)); }
            if let Some(t) = self.temp { stats.push((format!("{t}°C"), ink)); }
            if let Some(l) = self.load { stats.push((format!("load {l:.2}"), dim)); }
        }
        // a narrow screen (a high scale) has no room for all of it: the last stats go first
        let room = left_end + if dots > 0 { span + 20.0 } else { 10.0 };
        while !stats.is_empty() {
            let sw = stats.iter().map(|(t, _)| self.text.width(t) + 12.0).sum::<f32>() - 12.0;
            if rx - sw - if any { 25.0 } else { 0.0 } - 14.0 >= room {
                break;
            }
            stats.pop();
        }
        if !stats.is_empty() {
            let widths: Vec<f32> = stats.iter().map(|(t, _)| self.text.width(t)).collect();
            let sw = widths.iter().sum::<f32>() + 12.0 * (stats.len() - 1) as f32;
            let mut tx = seg(&mut rx, &mut any, &mut rc, sw);
            for ((t, c), tw) in stats.iter().zip(&widths) {
                self.text.draw(&mut rc, tx, base, t, *c);
                tx += tw + 12.0;
            }
        }
        let right_start = if any { (rx - 14.0).max(0.0) } else { w as f32 };
        if any {
            Self::island(&mut cv, right_start, w as f32 - right_start);
            cv.over(&rc, 0, 0);
        }

        // middle island: one star per star of the sky; the bright one is where you are
        self.star_x.clear();
        if dots > 0 {
            let n = dots;
            let x0 = mid_x(w as f32, span, left_end, right_start);
            Self::island(&mut cv, x0, span);
            let cur = st.stars.iter().position(|s| s.name == st.current).unwrap_or(0);
            for (i, s) in st.stars.iter().take(n).enumerate() {
                let sx = x0 + 6.0 + STAR_PITCH * (i as f32 + 0.5);
                self.star_x.push(sx);
                let lift = if self.hover_star == Some(i) { 1.0 } else { 0.0 };
                if i == cur {
                    cv.round_rect(sx - 17.0, cy - 17.0, 34.0, 34.0, 17.0, rgba(p.star, 0.06));
                    cv.round_rect(sx - 12.0, cy - 12.0, 24.0, 24.0, 12.0, rgba(p.star, 0.10));
                    cv.sparkle(sx, cy, 11.5, rgba(p.text, 1.0));
                } else {
                    let halo = 0.03 + 0.012 * ((i * 5) % 4) as f32; // each one a slightly different halo
                    cv.round_rect(sx - 9.0, cy - 9.0, 18.0, 18.0, 9.0, rgba(p.star, halo + 0.03 * lift));
                    cv.sparkle(sx, cy, 5.5 + 1.5 * lift, rgba(p.text, if lift > 0.0 { 0.95 } else if s.windows > 0 { 0.8 } else { 0.55 }));
                }
                self.hit(sx - STAR_PITCH / 2.0, STAR_PITCH, Act::Goto(i));
            }
        }

        // the name of the star the pointer is on, floating under it
        if let Some(i) = self.hover_star.filter(|&i| i < st.stars.len() && i < self.star_x.len()) {
            let label = format!("star {} \u{b7} {}", i + 1, st.stars[i].name);
            let (tx, tw) = tip_box(self.star_x[i], self.text.width(&label), w as f32);
            let ty = ISLAND_H as f32 + 4.0;
            cv.round_rect(tx, ty, tw, 24.0, 12.0, rgba(p.text, 0.12));
            cv.round_rect(tx + 1.0, ty + 1.0, tw - 2.0, 22.0, 11.0, rgba(p.panel, 0.92));
            self.text.draw(&mut cv, tx + 12.0, ty + 17.0, &label, ink);
        }
        cv
    }

    /// Autohide's strip: a short line at the top edge until the pointer touches it.
    fn strip(&self) -> Canvas {
        let (w, h) = (self.width as usize, HIDDEN_H as usize);
        let mut cv = Canvas { w, h, px: vec![0; w * h] };
        let p = palette();
        let x = (w as f32 - 440.0).max(0.0) / 2.0;
        cv.round_rect(x, 0.0, 440.0_f32.min(w as f32), 5.0, 2.5, rgba(p.text, 0.18));
        cv.round_rect(x + 1.0, 1.0, 440.0_f32.min(w as f32) - 2.0, 3.0, 1.5, rgba(p.panel, 0.95));
        cv
    }

    /// The pointer is on star `i` (or none): redraw if that changed.
    fn set_hover(&mut self, i: Option<usize>) {
        if self.hover_star != i {
            self.hover_star = i;
            self.dirty = true;
        }
    }

    /// Autohide: shrink to the strip at the top edge, or grow back to the pill. The buffer follows the next configure.
    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
        self.left_at = None;
        self.layer.set_size(0, if hidden { HIDDEN_H } else { SURF_H });
        self.layer.set_margin(if hidden { 0 } else { 8 }, 12, 0, 12);
        self.layer.commit();
        self.dirty = true;
    }

    fn open_menu(&mut self, qh: &QueueHandle<Self>, shell: &LayerShell, menu: menu::Menu) {
        let surface = self.compositor.create_surface(qh);
        let layer = shell.create_layer_surface(qh, surface, Layer::Overlay, Some("seiza-bar-menu"), self.output.as_ref());
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1); // the whole screen, the bar's room included
        layer.commit();
        self.popup = Some(Popup { layer, menu, size: (0, 0) });
    }

    fn draw_menu(&mut self) {
        let Some(pop) = &self.popup else { return };
        let (w, h) = (pop.size.0 as usize, pop.size.1 as usize);
        if w == 0 || h == 0 {
            return;
        }
        let mut cv = Canvas { w, h, px: vec![0; w * h] };
        pop.menu.draw(&mut cv, &mut self.text);
        let Ok((buffer, canvas)) = self.pool.create_buffer(w as i32, h as i32, w as i32 * 4, wl_shm::Format::Argb8888) else { return };
        // shortcut: little-endian, as in `tick`.
        let bytes = unsafe { std::slice::from_raw_parts(cv.px.as_ptr() as *const u8, cv.px.len() * 4) };
        canvas[..bytes.len()].copy_from_slice(bytes);
        let surface = pop.layer.wl_surface();
        surface.damage_buffer(0, 0, w as i32, h as i32);
        buffer.attach_to(surface).expect("buffer attach");
        pop.layer.commit();
    }

    fn menu_pointer(&mut self, e: &PointerEvent) {
        let Some(pop) = &mut self.popup else { return };
        let (x, y, screen) = (e.position.0 as f32, e.position.1 as f32, pop.size.0 as f32);
        match e.kind {
            PointerEventKind::Motion { .. } => {
                if pop.menu.motion(&mut self.text, screen, x, y) {
                    self.draw_menu();
                }
            }
            PointerEventKind::Press { .. } => match pop.menu.press(&mut self.text, screen, x, y) {
                menu::Press::Stay => self.draw_menu(),
                press => {
                    if let (menu::Press::Send(id), Some(t)) = (press, &self.tray) {
                        t.choose(&pop.menu, id);
                    }
                    self.popup = None;
                    self.left_at = Some(Instant::now()); // autohide: the bar may go now
                }
            },
            _ => {}
        }
    }

    fn tick(&mut self, qh: &QueueHandle<Self>) {
        let clock = format!("{}{}", date_text(), time_text());
        if clock != self.clock {
            self.clock = clock;
            self.dirty = true;
        }
        if self.last_poll.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.last_poll = Some(Instant::now());
            let battery = read_battery();
            let counters = read_cpu_counters();
            let cpu = match (self.cpu_prev, counters) {
                (Some((t0, i0)), Some((t1, i1))) if t1 > t0 => Some((100.0 * (1.0 - (i1 - i0) as f64 / (t1 - t0) as f64)).round() as u32),
                _ => self.cpu,
            };
            self.cpu_prev = counters;
            let (ram, temp, load) = (read_ram_pct(), read_temp(), read_load());
            let load = load.map(|l| (l * 100.0).round() / 100.0);
            if (battery, cpu, ram, temp, load) != (self.battery, self.cpu, self.ram, self.temp, self.load) {
                (self.battery, self.cpu, self.ram, self.temp, self.load) = (battery, cpu, ram, temp, load);
                if self.batt_time.is_some() {
                    self.batt_time = Some(estimate()); // plugged in, unplugged or drained a step
                }
                self.dirty = true;
            }
        }
        let polled = self.polled.lock().unwrap().clone();
        if let Some(p) = polled
            && (&p.media, p.mic, p.net, p.bt, p.volume, p.unread) != (&self.media, self.mic, self.net, self.bt, self.volume, self.unread) {
                (self.media, self.mic, self.net, self.bt, self.volume, self.unread) = (p.media, p.mic, p.net, p.bt, p.volume, p.unread);
                self.dirty = true;
            }
        if self.show.autohide && !self.hidden && self.popup.is_none() && self.left_at.is_some_and(|t| t.elapsed() > HIDE_AFTER) {
            self.set_hidden(true);
        }
        if !self.configured || self.frame_pending || !self.dirty {
            return;
        }
        self.dirty = false;
        let cv = if self.hidden { self.strip() } else { self.render() };
        if let (Ok(path), Some(_)) = (std::env::var("SEIZA_BAR_DUMP"), &self.state) { // debugging aid: write the bar as PPM and quit
            let mut ppm = format!("P6 {} {} 255\n", cv.w, cv.h).into_bytes();
            ppm.extend(cv.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(path, ppm).unwrap();
            self.exit = true;
            return;
        }
        let (buffer, canvas) = self
            .pool
            .create_buffer(cv.w as i32, cv.h as i32, cv.w as i32 * 4, wl_shm::Format::Argb8888)
            .expect("create buffer");
        // shortcut: assumes a little-endian host, which Argb8888 in memory then matches.
        let bytes = unsafe { std::slice::from_raw_parts(cv.px.as_ptr() as *const u8, cv.px.len() * 4) };
        canvas[..bytes.len()].copy_from_slice(bytes);
        let surface = self.layer.wl_surface();
        surface.damage_buffer(0, 0, cv.w as i32, cv.h as i32);
        surface.frame(qh, FrameCallbackData(surface.clone()));
        buffer.attach_to(surface).expect("buffer attach");
        self.layer.commit();
        self.frame_pending = true;
    }
}

impl CompositorHandler for Bar {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        if self.dirty {
            self.tick(qh); // something changed while the last frame was on its way
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, o: &wl_output::WlOutput) {
        if s == self.layer.wl_surface() {
            self.output = Some(o.clone());
        }
    }
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Bar {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Bar {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if layer.wl_surface() == self.layer.wl_surface() {
            self.exit = true;
        } else {
            self.popup = None;
        }
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        if layer.wl_surface() != self.layer.wl_surface() {
            if let Some(pop) = self.popup.as_mut().filter(|p| p.layer.wl_surface() == layer.wl_surface()) {
                pop.size = c.new_size;
                self.draw_menu();
            }
            return;
        }
        self.width = c.new_size.0.max(1);
        self.configured = true;
        self.dirty = true;
        // only the islands take the pointer: what floats under them (a star's name) lets clicks through
        if !self.hidden
            && let Ok(region) = smithay_client_toolkit::compositor::Region::new(&self.compositor) {
                region.add(0, 0, self.width as i32, ISLAND_H as i32);
                self.layer.wl_surface().set_input_region(Some(region.wl_region()));
            }
    }
}

impl SeatHandler for Bar {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer
            && let Some(p) = self.pointer.take() {
                p.release();
            }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for Bar {
    fn pointer_frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            if self.popup.as_ref().is_some_and(|p| &e.surface == p.layer.wl_surface()) {
                self.menu_pointer(e);
                continue;
            }
            if &e.surface != self.layer.wl_surface() {
                continue;
            }
            match e.kind {
                PointerEventKind::Enter { .. } if self.hidden => self.set_hidden(false),
                PointerEventKind::Enter { .. } => self.left_at = None,
                PointerEventKind::Leave { .. } => {
                    self.left_at = Some(Instant::now());
                    self.set_hover(None);
                    self.dirty |= self.batt_time.take().is_some();
                }
                PointerEventKind::Motion { .. } => {
                    let x = e.position.0 as f32;
                    let on = self.hits.iter().find_map(|&(a, b, act)| match act {
                        Act::Goto(i) if x >= a && x < b => Some(i),
                        _ => None,
                    });
                    self.set_hover(on);
                    // the label grows leftwards, so the pointer stays inside it
                    let over = x >= self.batt_hit.0 && x < self.batt_hit.1;
                    if over != self.batt_time.is_some() {
                        self.batt_time = over.then(estimate);
                        self.dirty = true;
                    }
                }
                _ => {}
            }
            let x = e.position.0 as f32;
            let on_volume = x >= self.vol_hit.0 && x < self.vol_hit.1;
            if let PointerEventKind::Press { button, .. } = e.kind {
                let method = match button { BTN_LEFT => "Activate", BTN_MIDDLE => "SecondaryActivate", _ => "" };
                if let (Some(i), Some(t)) = (self.tray_hits.iter().position(|&(a, b)| x >= a && x < b), &self.tray) {
                    if button == BTN_RIGHT {
                        let (a, b) = self.tray_hits[i];
                        t.menu(i, (a + b) / 2.0 + 12.0, self.menus.clone()); // 12: the bar's side margin
                    } else if !method.is_empty() {
                        t.click(i, method);
                    }
                    continue;
                }
                let within = |r: (f32, f32)| x >= r.0 && x < r.1;
                if button == BTN_RIGHT && within(self.net_hit) {
                    if self.net != "eth" {
                        toggle_wifi(self.poke.clone());
                    }
                    continue;
                }
                if button == BTN_RIGHT && within(self.bt_hit) {
                    toggle_bluetooth(self.bt, self.poke.clone());
                    continue;
                }
            }
            if let PointerEventKind::Press { button: BTN_LEFT, .. } = e.kind
                && let Some(&(_, _, act)) = self.hits.iter().find(|&&(a, b, _)| x >= a && x < b) {
                    match act {
                        Act::Goto(i) => drop(seiza_common::command(&format!("seiza goto {}", i + 1))),
                        Act::Media => launch(Command::new("playerctl").arg("play-pause")),
                        Act::Shot => launch(Command::new("seiza-shot").arg("area")),
                        Act::Mic => {
                            wpctl(&["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"]);
                            let _ = self.poke.send(Poke::All);
                        }
                        Act::Panel => launch(&mut Command::new("seiza-panel")),
                    }
                    continue;
                }
            match e.kind {
                PointerEventKind::Press { button: BTN_LEFT, .. } if on_volume => {
                    wpctl(&["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
                    let _ = self.poke.send(Poke::All);
                }
                PointerEventKind::Press { button: BTN_LEFT, .. } if x >= self.mode_hit.0 && x < self.mode_hit.1 => {
                    launch(&mut Command::new("seiza-carousel")); // the constellation view is its own program (pressing again closes it)
                }
                PointerEventKind::Axis { vertical, .. } if on_volume && vertical.absolute != 0.0 => {
                    // scrolling up (negative) raises it; -l 1.0 stops it at 100%
                    wpctl(if vertical.absolute < 0.0 { &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"] } else { &["set-volume", "@DEFAULT_AUDIO_SINK@", "5%-"] });
                    let _ = self.poke.send(Poke::All);
                }
                _ => {}
            }
        }
        if self.dirty {
            self.tick(qh); // draw now, not at the next tick
        }
    }
}

impl ShmHandler for Bar {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(Bar);

impl ProvidesRegistryState for Bar {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(Bar);

fn main() {
    let conn = Connection::connect_to_env().expect("no Wayland compositor to connect to");
    let (globals, event_queue) = registry_queue_init(&conn).unwrap();
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor missing");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("compositor has no layer-shell");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm missing");

    // `--on NAME`: the copy for another monitor, which the compositor starts; its namespace says which.
    let on = std::env::args().skip_while(|a| a != "--on").nth(1);
    if on.is_some() && !seiza_common::config::flag("bar", "screens", true) {
        return;
    }
    let namespace = on.as_ref().map_or("seiza-bar".to_string(), |n| format!("seiza-bar@{n}"));
    let layer = layer_shell.create_layer_surface(&qh, compositor.create_surface(&qh), Layer::Top, Some(namespace), None);
    layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
    layer.set_margin(8, 12, 0, 12); // islands floating off the edges, not an edge-to-edge strip
    let autohide = seiza_common::config::flag("bar", "autohide", false);
    layer.set_exclusive_zone(if autohide { 0 } else { ISLAND_H as i32 + 8 }); // a hiding bar floats over the windows; the room for a star's name is not reserved
    layer.set_size(0, if autohide { HIDDEN_H } else { SURF_H });
    if autohide {
        layer.set_margin(0, 12, 0, 12);
    }
    layer.commit();

    let (menus, menus_rx) = channel::channel::<menu::Menu>();
    let polled = Arc::new(Mutex::new(None));
    let (fresh, fresh_rx) = channel::channel();
    let poke = spawn_poller(polled.clone(), fresh);
    let mut app = Bar {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        pool: SlotPool::new(4096, &shm).expect("shm pool"),
        shm,
        layer,
        compositor,
        pointer: None,
        width: 1,
        configured: false,
        hidden: autohide,
        left_at: None,
        frame_pending: false,
        dirty: true,
        exit: false,
        state: None,
        clock: String::new(),
        text: Text::new(shared_font(), FONT_PX),
        hits: Vec::new(),
        battery: None,
        batt_hit: (0.0, 0.0),
        batt_time: None,
        volume: None,
        last_poll: None,
        unread: 0,
        polled,
        poke,
        vol_hit: (0.0, 0.0),
        mode_hit: (0.0, 0.0),
        hover_star: None,
        star_x: Vec::new(),
        tray: None,
        tray_hits: Vec::new(),
        net_hit: (0.0, 0.0),
        bt_hit: (0.0, 0.0),
        popup: None,
        menus,
        output: None,
        cpu: None,
        cpu_prev: None,
        show: Modules::load(),
        ram: None,
        temp: None,
        load: None,
        media: None,
        mic: None,
        net: "off",
        bt: false,
        weather: Default::default(),
    };
    if app.show.weather {
        let (cell, place) = (app.weather.clone(), seiza_common::config::get("weather", "place").unwrap_or_default());
        let units = if seiza_common::config::get("weather", "units").as_deref() == Some("imperial") { "u" } else { "m" };
        let place = seiza_common::config::url_place(&place);
        thread::spawn(move || loop {
            let url = format!("https://wttr.in/{place}?{units}&format=%25t");
            if let Ok(o) = Command::new("curl").args(["-sf", "-m", "10", &url]).output() {
                let t = String::from_utf8_lossy(&o.stdout).trim().replace('+', "");
                if o.status.success() && !t.is_empty() && t.len() < 12 { // an error page is long
                    *cell.lock().unwrap() = t;
                }
            }
            thread::sleep(Duration::from_secs(1200));
        });
    }

    let menu_qh = qh.clone();
    let mut event_loop: EventLoop<Bar> = EventLoop::try_new().unwrap();
    let handle = event_loop.handle();
    WaylandSource::new(conn, event_queue).insert(handle.clone()).unwrap();

    let primary = on.is_none();
    let (tx, rx) = channel::channel();
    thread::spawn(move || seiza_common::subscribe(|st| tx.send(st).is_ok()));
    let state_qh = qh.clone();
    handle
        .insert_source(rx, move |ev, _, app: &mut Bar| {
            if let channel::Event::Msg(mut st) = ev {
                let view = st.view_of(on.as_deref()); // each monitor has its own current star and overview
                (st.current, st.overview, st.zoom, st.cam, st.screen) = (view.current, view.overview, view.zoom, view.cam, view.screen);
                // the camera changes on every frame of a glide and the bar does not show it
                let changed = app.state.as_ref().is_none_or(|o| shows(o) != shows(&st));
                app.state = Some(st);
                if changed {
                    app.dirty = true;
                    app.tick(&state_qh);
                }
            }
        })
        .unwrap();
    handle
        .insert_source(Timer::from_duration(TICK), move |_, _, app| {
            app.tick(&qh);
            TimeoutAction::ToDuration(TICK)
        })
        .unwrap();

    let (wake, wake_rx) = channel::channel();
    if primary { // there is one tray watcher per session
        app.tray = tray::Tray::start(wake);
    }
    handle.insert_source(wake_rx, |_, _, app: &mut Bar| app.dirty = true).unwrap();
    let fresh_qh = menu_qh.clone();
    handle.insert_source(fresh_rx, move |_, _, app: &mut Bar| app.tick(&fresh_qh)).unwrap();
    let qh_menu = menu_qh;
    handle
        .insert_source(menus_rx, move |ev, _, app: &mut Bar| {
            if let channel::Event::Msg(menu) = ev {
                app.open_menu(&qh_menu, &layer_shell, menu);
            }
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
    fn the_stars_make_way_for_a_wide_side() {
        assert_eq!(super::mid_x(1920.0, 420.0, 300.0, 1300.0), 750.0);
        assert_eq!(super::mid_x(1536.0, 420.0, 230.0, 850.0), 420.0);
    }

    #[test]
    fn a_stars_name_stays_on_the_bar() {
        assert_eq!(tip_box(500.0, 76.0, 1000.0), (450.0, 100.0), "centred under the star");
        assert_eq!(tip_box(10.0, 76.0, 1000.0).0, 0.0, "not off the left edge");
        assert_eq!(tip_box(995.0, 76.0, 1000.0).0, 900.0, "not off the right edge");
    }
}

#[cfg(test)]
mod poll_tests {
    use super::*;

    #[test]
    fn only_device_events_and_old_readings_cause_a_read() {
        assert!(audio_event("Event 'change' on sink #56") && audio_event("Event 'change' on source #57") && audio_event("Event 'change' on server #0"));
        assert!(!audio_event("Event 'new' on client #9") && !audio_event("Event 'change' on sink-input #3"));
        let ago = |s| Instant::now().checked_sub(Duration::from_secs(s));
        assert!(stale(None, true) && stale(ago(3), false) && stale(ago(31), true));
        assert!(!stale(ago(3), true) && !stale(ago(0), false));
    }
}

#[cfg(test)]
mod battery_tests {
    #[test]
    fn upower_times_read_as_hours_and_minutes() {
        let t = super::time_left;
        assert_eq!(t("    state: discharging\n    time to empty:       18.0 minutes\n").as_deref(), Some("18m left"));
        assert_eq!(t("    time to full:        2.3 hours").as_deref(), Some("2h 18m to full"));
        assert_eq!(t("    state: fully-charged\n"), None);
    }
}
