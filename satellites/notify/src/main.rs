//! seiza-notify: the desktop notification daemon (org.freedesktop.Notifications). Toasts stack under
//! the bar at the top right and fade away; `notify-send` and every app that talks D-Bus lands here.
//! If another daemon (mako, dunst) already owns the name this exits. `seiza-notify --dump out.ppm` draws a sample.
//! Each toast has a × to dismiss it, and buttons for the actions its sender offers; one with a "default" action
//! can be clicked anywhere. The surface takes clicks only there, the rest falls through to the windows below.
//! shortcut: no icons, and history is only a log file for seiza-panel.
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{channel, Receiver, Sender},
        Mutex,
    },
    time::{Duration, Instant},
};

use seiza_common::{
    draw::{shared_font, Canvas, Text},
    palette::{palette, rgba},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::client::{
        globals::registry_queue_init,
        protocol::{wl_callback, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        Connection, Dispatch, QueueHandle,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use zbus::zvariant::Value;

const W: u32 = 354;
const GAP: u32 = 12;
const MAX_TOASTS: usize = 4;
const H: u32 = MAX_TOASTS as u32 * 129 + (MAX_TOASTS as u32 - 1) * GAP; // four of the tallest toast (two body lines and buttons)
const BUTTONS_H: f32 = 32.0;
const DEFAULT: &str = "default"; // the action of clicking the toast itself
const BTN_LEFT: u32 = 0x110;
const FADE: f32 = 0.25; // seconds to fade in and out
const PATH: &str = "/org/freedesktop/Notifications";
const IFACE: &str = "org.freedesktop.Notifications";

#[derive(Clone)]
struct Toast {
    id: u32,
    app: String,
    summary: String,
    body: String,
    critical: bool,
    actions: Vec<(String, String)>, // (key, label)
    born: Instant,
    ttl: Duration,
}

enum Msg {
    Show(Toast),
    Close(u32),
}

/// Words wrapped greedily into at most `lines` lines of `max_w` pixels, keeping the text's own line breaks;
/// a line ends in "…" where something was cut.
fn fit(t: &mut Text, s: &str, max_w: f32, lines: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for para in s.lines() {
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if t.width(&next) <= max_w || cur.is_empty() {
                cur = next;
            } else {
                out.push(std::mem::replace(&mut cur, word.to_string()));
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    let cut = out.len() > lines;
    out.truncate(lines);
    for (i, l) in out.iter_mut().enumerate() {
        if (cut && i + 1 == lines) || t.width(l) > max_w {
            while t.width(&format!("{l}…")) > max_w && l.pop().is_some() {}
            l.truncate(l.trim_end().len());
            l.push('…');
        }
    }
    out
}

/// A notification body as plain text: the markup apps send (<b>, <i>, <u>, <a>, <img>, <br>) is dropped
/// and entities are decoded. Anything else with a "<" or "&" is left as written.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find(['<', '&']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = if rest.starts_with('<') { '>' } else { ';' };
        let token = rest.find(end).map(|n| &rest[1..n]);
        let decoded = token.and_then(|tok| if end == '>' { tag(tok) } else { entity(tok) });
        match (token, decoded) {
            (Some(tok), Some(d)) => {
                out.push_str(&d);
                rest = &rest[tok.len() + 2..];
            }
            _ => {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// What a known tag leaves behind.
fn tag(t: &str) -> Option<String> {
    let name = t.trim_start_matches('/').split([' ', '/']).next()?.to_ascii_lowercase();
    match name.as_str() {
        "br" => Some("\n".into()),
        "b" | "i" | "u" | "a" | "img" => Some(String::new()),
        _ => None,
    }
}

fn entity(e: &str) -> Option<String> {
    let c = match e {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let n = e.strip_prefix('#')?;
            let n = match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(n)?
        }
    };
    Some(c.into())
}

/// Fade the rows y0..y1 of the canvas to `k` (0..=1); the pixels are premultiplied ARGB.
fn fade(cv: &mut Canvas, y0: usize, y1: usize, k: f32) {
    let k = (k.clamp(0.0, 1.0) * 256.0) as u32;
    for px in cv.px[y0 * cv.w..y1.min(cv.h) * cv.w].iter_mut() {
        let ch = |shift: u32| ((*px >> shift & 0xFF) * k) >> 8;
        *px = ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0);
    }
}

/// One line per notification in $XDG_RUNTIME_DIR/seiza-notifications (unix time, app, summary, body, tab
/// separated), which seiza-panel lists. It lives in the runtime dir, so a reboot clears it.
fn log(t: &Toast) {
    use std::io::Write;
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let one = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::path::Path::new(&dir).join("seiza-notifications")) {
        let _ = writeln!(f, "{now}\t{}\t{}\t{}", one(&t.app), one(&t.summary), one(&t.body));
    }
}

/// Do not disturb (the panel's "quiet" switch) holds back every toast but a critical one; all are still logged.
fn silenced(quiet: bool, critical: bool) -> bool {
    quiet && !critical
}

type Rect = (f32, f32, f32, f32);

/// The three type sizes of a toast, built once: a font takes tens of milliseconds to set up, a frame has 16.
struct Fonts {
    small: Text,
    title: Text,
    body: Text,
}

impl Fonts {
    fn new() -> Fonts {
        let font = shared_font();
        Fonts { small: Text::new(font.clone(), 11.0), title: Text::new(font.clone(), 15.0), body: Text::new(font, 13.0) }
    }
}

/// Where each toast sits: its top, its height and its wrapped body lines. A toast is 65 px plus 16 per body line.
fn slots(toasts: &[Toast], body: &mut Text) -> Vec<(f32, f32, Vec<String>)> {
    let mut y = 0.0;
    toasts
        .iter()
        .take(MAX_TOASTS)
        .map(|t| {
            let lines = fit(body, &t.body, W as f32 - 44.0 - 18.0, 2);
            let h = 65.0 + 16.0 * lines.len() as f32 + if t.actions.iter().any(|a| a.0 != DEFAULT) { BUTTONS_H } else { 0.0 };
            let slot = (y, h, lines);
            y += h + GAP as f32;
            slot
        })
        .collect()
}

/// The × of a toast whose top is at `y`.
fn close_box(y: f32) -> Rect {
    (W as f32 - 38.0, y + 12.0, 24.0, 24.0)
}

/// Something clickable: the toast it belongs to, where it is, and the action it invokes (None: the ×).
type Spot = (u32, Rect, Option<String>);

/// The first spot under the point; render lists a toast's × and buttons before the toast itself.
fn hit(spots: &[Spot], x: f32, y: f32) -> Option<&Spot> {
    spots.iter().find(|(_, (bx, by, bw, bh), _)| x >= *bx && x < bx + bw && y >= *by && y < by + bh)
}

fn ago(secs: u64) -> String {
    match secs {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", secs / 60),
        _ => format!("{}h", secs / 3600),
    }
}

/// The canvas and what is clickable on it. `hover` is the pointer's place on the surface.
fn render(toasts: &[Toast], now: Instant, hover: Option<(f32, f32)>, fonts: &mut Fonts) -> (Canvas, Vec<Spot>) {
    let (w, h) = (W as usize, H as usize);
    let mut cv = Canvas { w, h, px: vec![0; w * h] };
    let p = palette();
    let Fonts { small, title, body } = fonts;
    let mut boxes: Vec<Spot> = vec![];
    let under = |(bx, by, bw, bh): Rect| hover.is_some_and(|(x, y)| x >= bx && x < bx + bw && y >= by && y < by + bh);
    for (t, (y, th, lines)) in toasts.iter().zip(slots(toasts, body)) {
        let age = now.duration_since(t.born).as_secs_f32();
        let left = t.ttl.as_secs_f32() - age;
        let vis = (age / FADE).min(left / FADE).clamp(0.0, 1.0);
        cv.round_rect(0.0, y, W as f32, th, 16.0, rgba(p.star, 0.2));
        cv.round_rect(1.0, y + 1.0, W as f32 - 2.0, th - 2.0, 15.0, rgba(p.panel, 0.94));
        let accent = if t.critical { p.pink } else { p.star };
        cv.sparkle(22.0, y + 24.0, 8.0, rgba(accent, 1.0));
        let (x, tw) = (44.0, W as f32 - 44.0 - 18.0);
        let when = ago(age as u64);
        let when_x = W as f32 - 52.0 - small.width(&when);
        let oops_w = if t.critical { small.width("oops..") + 8.0 } else { 0.0 };
        let app = seiza_common::draw::fit(small, &t.app.to_lowercase(), when_x - 8.0 - x - oops_w);
        let app_w = small.width(&app);
        small.draw(&mut cv, x, y + 28.0, &app, rgba(p.text, 0.5));
        if t.critical {
            small.draw(&mut cv, x + app_w + 8.0, y + 28.0, "oops..", rgba(accent, 0.85));
        }
        small.draw(&mut cv, when_x, y + 28.0, &when, rgba(p.text, 0.45));
        let (bx, by, bw, bh) = close_box(y);
        let (cx, cy, over) = (bx + bw / 2.0, by + bh / 2.0, under((bx, by, bw, bh)));
        if over {
            cv.round_rect(bx, by, bw, bh, bw / 2.0, rgba(p.text, 0.1));
        }
        let ink = rgba(p.text, if over { 0.9 } else { 0.5 });
        cv.polyline(&[(cx - 4.0, cy - 4.0), (cx + 4.0, cy + 4.0)], 1.5, ink);
        cv.polyline(&[(cx - 4.0, cy + 4.0), (cx + 4.0, cy - 4.0)], 1.5, ink);
        boxes.push((t.id, (bx, by, bw, bh), None));
        let head = fit(title, &t.summary, tw, 1);
        title.draw(&mut cv, x, y + 48.0, head.first().map_or("", String::as_str), rgba(p.text, 1.0));
        for (j, l) in lines.iter().enumerate() {
            body.draw(&mut cv, x, y + 66.0 + 16.0 * j as f32, l, rgba(p.text, 0.75));
        }
        let mut left = x;
        for (key, label) in t.actions.iter().filter(|a| a.0 != DEFAULT).take(3) {
            let label = seiza_common::draw::fit(small, label, 76.0);
            let r = (left, y + th - 36.0, small.width(&label) + 22.0, 24.0);
            cv.round_rect(r.0, r.1, r.2, r.3, 12.0, rgba(p.text, if under(r) { 0.22 } else { 0.1 }));
            small.draw(&mut cv, r.0 + 11.0, r.1 + 16.0, &label, rgba(p.text, 0.9));
            boxes.push((t.id, r, Some(key.clone())));
            left += r.2 + 6.0;
        }
        if t.actions.iter().any(|a| a.0 == DEFAULT) {
            boxes.push((t.id, (0.0, y, W as f32, th), Some(DEFAULT.into())));
        }
        fade(&mut cv, y as usize, (y + th) as usize, vis);
    }
    (cv, boxes)
}

struct Notify {
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    compositor: CompositorState,
    pointer: Option<wl_pointer::WlPointer>,
    hover: Option<(f32, f32)>,   // the pointer on the surface
    boxes: Vec<Spot>,            // what is clickable, as of the last draw
    fonts: Fonts,
    shm: Shm,
    pool: SlotPool,
    layer: LayerSurface,
    configured: bool,
    frame_pending: bool,
    toasts: Vec<Toast>,
    rx: Receiver<Msg>,
    bus: Option<zbus::blocking::Connection>,
}

impl Notify {
    fn signal_closed(&self, id: u32, reason: u32) {
        if let Some(bus) = &self.bus {
            let _ = bus.emit_signal(None::<&str>, PATH, IFACE, "NotificationClosed", &(id, reason));
        }
    }

    fn drain(&mut self) {
        let msgs: Vec<Msg> = self.rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Show(t) => match self.toasts.iter_mut().find(|o| o.id == t.id) {
                    Some(old) => *old = Toast { born: old.born, ..t }, // a replace keeps its place and its fade
                    None => {
                        log(&t);
                        if silenced(seiza_common::config::flag("panel", "quiet", false), t.critical) {
                            self.signal_closed(t.id, 1); // a sender waiting on it must not hang
                        } else {
                            self.toasts.insert(0, t)
                        }
                    }
                },
                Msg::Close(id) => {
                    self.toasts.retain(|t| t.id != id);
                    self.signal_closed(id, 3);
                }
            }
        }
        let now = Instant::now();
        let gone: Vec<u32> = self.toasts.iter().filter(|t| now.duration_since(t.born) >= t.ttl).map(|t| t.id).collect();
        self.toasts.retain(|t| !gone.contains(&t.id));
        for id in gone {
            self.signal_closed(id, 1);
        }
        self.toasts.truncate(MAX_TOASTS);
    }

    /// Redraw, and keep asking for frames while a toast is up (the fades need them).
    fn draw(&mut self, qh: &QueueHandle<Self>) {
        if !self.configured || self.frame_pending {
            return;
        }
        self.drain();
        let (cv, boxes) = render(&self.toasts, Instant::now(), self.hover, &mut self.fonts);
        self.boxes = boxes;
        if let Ok(region) = Region::new(&self.compositor) {
            for (_, (x, y, w, h), _) in &self.boxes {
                region.add(*x as i32, *y as i32, *w as i32, *h as i32); // only these take clicks
            }
            self.layer.wl_surface().set_input_region(Some(region.wl_region()));
        }
        let (buffer, canvas) = self.pool.create_buffer(W as i32, H as i32, W as i32 * 4, wl_shm::Format::Argb8888).expect("create buffer");
        let bytes = unsafe { std::slice::from_raw_parts(cv.px.as_ptr() as *const u8, cv.px.len() * 4) };
        canvas[..bytes.len()].copy_from_slice(bytes);
        let surface = self.layer.wl_surface();
        surface.damage_buffer(0, 0, W as i32, H as i32);
        if !self.toasts.is_empty() {
            surface.frame(qh, FrameCallbackData(surface.clone()));
            self.frame_pending = true;
        }
        buffer.attach_to(surface).expect("buffer attach");
        self.layer.commit();
    }
}

impl CompositorHandler for Notify {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        self.draw(qh);
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Notify {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Notify {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        std::process::exit(0);
    }
    fn configure(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &LayerSurface, _: LayerSurfaceConfigure, _: u32) {
        if !self.configured {
            self.configured = true;
            self.draw(qh);
        }
    }
}

impl SeatHandler for Notify {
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

impl PointerHandler for Notify {
    fn pointer_frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            if &e.surface != self.layer.wl_surface() {
                continue;
            }
            let at = (e.position.0 as f32, e.position.1 as f32);
            match e.kind {
                PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } => self.hover = Some(at),
                PointerEventKind::Leave { .. } => self.hover = None,
                PointerEventKind::Press { button: BTN_LEFT, .. } => {
                    if let Some((id, _, action)) = hit(&self.boxes, at.0, at.1).cloned() {
                        if let Some(key) = action
                            && let Some(bus) = &self.bus
                        {
                            let _ = bus.emit_signal(None::<&str>, PATH, IFACE, "ActionInvoked", &(id, key));
                        }
                        self.toasts.retain(|t| t.id != id);
                        self.signal_closed(id, 2); // 2 = dismissed by the user
                        self.hover = None;
                    }
                }
                _ => {}
            }
        }
        self.draw(qh); // a no-op while a frame is pending; the toasts keep frames coming
    }
}

impl ShmHandler for Notify {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

struct Wake;

impl Dispatch<wl_callback::WlCallback, Wake> for Notify {
    fn event(state: &mut Self, _: &wl_callback::WlCallback, _: wl_callback::Event, _: &Wake, _: &Connection, qh: &QueueHandle<Self>) {
        state.frame_pending = false; // a toast arriving while idle: no frame callback is outstanding
        state.draw(qh);
    }
}

delegate_registry!(Notify);

impl ProvidesRegistryState for Notify {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(Notify);

/// The D-Bus side: turns calls into messages for the Wayland thread and pokes it awake.
struct Server {
    next: AtomicU32,
    tx: Mutex<Sender<Msg>>,
    conn: Connection,
    qh: QueueHandle<Notify>,
}

impl Server {
    fn send(&self, m: Msg) {
        if self.tx.lock().unwrap().send(m).is_ok() {
            self.conn.display().sync(&self.qh, Wake);
            let _ = self.conn.flush();
        }
    }
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<&str> {
        vec!["body", "actions"]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(&self, app: &str, replaces: u32, _icon: &str, summary: &str, body: &str, actions: Vec<&str>, hints: HashMap<&str, Value<'_>>, timeout: i32) -> u32 {
        let id = if replaces != 0 { replaces } else { self.next.fetch_add(1, Ordering::Relaxed) };
        let critical = hints.get("urgency").and_then(|v| u8::try_from(v).ok()) == Some(2);
        // -1 = the daemon's choice, 0 = never expires (capped at 30 s, so a forgotten one cannot pile up)
        let ttl = Duration::from_millis(match timeout { t if t > 0 => t as u64, 0 => 30_000, _ if critical => 15_000, _ => 6_000 });
        let actions = actions.as_chunks::<2>().0.iter().map(|[k, l]| (k.to_string(), l.to_string())).collect(); // sent as key, label, key, label..
        self.send(Msg::Show(Toast { id, app: app.into(), summary: summary.into(), body: plain(body), critical, actions, born: Instant::now(), ttl }));
        id
    }

    fn close_notification(&self, id: u32) {
        self.send(Msg::Close(id));
    }

    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("seiza", "seiza", env!("CARGO_PKG_VERSION"), "1.2")
    }
}

const BATTERY_ID: u32 = u32::MAX; // one fixed toast, so a worse warning replaces the last

/// 0 fine, 1 low (20% or less), 2 critical (10% or less). A charger always means fine.
fn battery_level(pct: u32, charging: bool) -> u8 {
    match (charging, pct) {
        (true, _) => 0,
        (_, 0..=10) => 2,
        (_, 11..=20) => 1,
        _ => 0,
    }
}

/// The level to remember and the toast for a level that just got worse. Plugging in starts the warnings over.
fn battery_alert(seen: u8, pct: u32, charging: bool) -> (u8, Option<Toast>) {
    let level = battery_level(pct, charging);
    if level <= seen {
        return (level, None);
    }
    let (summary, body, ttl) = if level == 2 { ("Battery very low", format!("{pct}% left, plug in now"), 30) } else { ("Battery low", format!("{pct}% left, plug in soon"), 10) };
    (level, Some(Toast { id: BATTERY_ID, app: "battery".into(), summary: summary.into(), body, critical: level == 2, actions: vec![], born: Instant::now(), ttl: Duration::from_secs(ttl) }))
}

/// Looks at the battery once a minute and raises a toast through the same queue D-Bus callers use.
fn watch_battery(tx: Sender<Msg>, conn: Connection, qh: QueueHandle<Notify>) {
    let mut seen = 0;
    loop {
        if let Some((pct, charging)) = seiza_common::sys::read_battery() {
            let (level, alert) = battery_alert(seen, pct, charging);
            seen = level;
            if let Some(t) = alert
                && tx.send(Msg::Show(t)).is_ok()
            {
                conn.display().sync(&qh, Wake);
                let _ = conn.flush();
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--dump") {
        let t = |id, summary: &str, body: &str, critical, secs: u64| Toast { id, app: "notify-send".into(), summary: summary.into(), body: body.into(), critical, actions: vec![], born: Instant::now() - Duration::from_secs(secs), ttl: Duration::from_secs(secs + 9) };
        let toasts = [t(1, "seiza.kdl has 1 mistake(s)", "line 12: unknown key \"zoom\" in the motion block, so the rest of the file was still applied", true, 1), t(2, "Download finished", "debian-13.iso", false, 60)];
        let (cv, _) = render(&toasts, Instant::now(), None, &mut Fonts::new());
        let mut ppm = format!("P6 {} {} 255\n", cv.w, cv.h).into_bytes();
        ppm.extend(cv.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
        std::fs::write(args.get(1).expect("--dump needs a file"), ppm).unwrap();
        return;
    }
    let conn = Connection::connect_to_env().expect("no Wayland compositor to connect to");
    let (globals, mut event_queue) = registry_queue_init(&conn).unwrap();
    let qh = event_queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor missing");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("compositor has no layer-shell");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm missing");

    let surface = compositor.create_surface(&qh);
    let empty = Region::new(&compositor).expect("wl_region");
    surface.set_input_region(Some(empty.wl_region())); // clicks go to whatever is behind the toasts
    let layer = layer_shell.create_layer_surface(&qh, surface, Layer::Overlay, Some("seiza-notify"), None);
    layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
    layer.set_margin(76, 25, 0, 0); // top-right lane: level with the widget cards, clear of the bar
    layer.set_exclusive_zone(0);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.set_size(W, H);
    layer.commit();

    let (tx, rx) = channel();
    let tx_battery = tx.clone();
    let server = Server { next: AtomicU32::new(1), tx: Mutex::new(tx), conn: conn.clone(), qh: qh.clone() };
    let bus = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.name(IFACE))
        .and_then(|b| b.serve_at(PATH, server))
        .and_then(|b| b.build());
    let bus = match bus {
        Ok(b) => b,
        Err(e) => return eprintln!("seiza-notify: not the notification daemon ({e})"),
    };

    let mut app = Notify {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        seat_state: SeatState::new(&globals, &qh),
        compositor,
        pointer: None,
        hover: None,
        boxes: vec![],
        fonts: Fonts::new(),
        pool: SlotPool::new(4096, &shm).expect("shm pool"),
        shm,
        layer,
        configured: false,
        frame_pending: false,
        toasts: vec![],
        rx,
        bus: Some(bus),
    };
    std::thread::spawn({
        let (conn, qh) = (conn.clone(), qh.clone());
        move || watch_battery(tx_battery, conn, qh)
    });
    loop {
        event_queue.blocking_dispatch(&mut app).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_wraps_and_cuts() {
        let mut t = Text::new(shared_font(), 13.0);
        let lines = fit(&mut t, "one two three four five six seven eight nine ten eleven twelve", 120.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'));
        assert!(lines.iter().all(|l| t.width(l) <= 120.0));
        assert_eq!(fit(&mut t, "short", 120.0, 2), ["short"]);
        assert!(fit(&mut t, "", 120.0, 2).is_empty());
    }

    #[test]
    fn one_long_word_and_line_breaks() {
        let mut t = Text::new(shared_font(), 13.0);
        let long = fit(&mut t, &"x".repeat(100), 120.0, 1);
        assert!(long[0].ends_with('…') && t.width(&long[0]) <= 120.0);
        assert_eq!(fit(&mut t, "one\n\ntwo", 120.0, 2), ["one", "two"]);
    }

    #[test]
    fn markup_is_dropped_and_entities_decoded() {
        assert_eq!(plain("<b>bold</b> <a href=\"u\">link</a><br/>&amp; &#233;"), "bold link\n& é");
        assert_eq!(plain("a < b > c & d; &lt;b&gt; é <é>"), "a < b > c & d; <b> é <é>");
    }

    fn toast(id: u32, body: &str) -> Toast {
        Toast { id, app: "app".into(), summary: "hello".into(), body: body.into(), critical: false, actions: vec![], born: Instant::now(), ttl: Duration::from_secs(9) }
    }

    #[test]
    fn quiet_lets_only_critical_ones_through() {
        assert!(silenced(true, false));
        assert!(!silenced(true, true) && !silenced(false, false));
    }

    #[test]
    fn toasts_are_as_tall_as_their_body_and_stack_with_a_gap() {
        let mut t = Text::new(shared_font(), 13.0);
        let s = slots(&[toast(1, "one line"), toast(2, &"word ".repeat(60)), toast(3, "")], &mut t);
        assert_eq!(s.iter().map(|x| x.1).collect::<Vec<_>>(), [81.0, 97.0, 65.0]);
        assert_eq!(s[1].0, 81.0 + GAP as f32);
        assert_eq!(s[2].0, 81.0 + 97.0 + 2.0 * GAP as f32);
    }

    #[test]
    fn only_the_cross_is_clickable_and_it_finds_its_toast() {
        let (_, boxes) = render(&[toast(7, "one line"), toast(9, "x")], Instant::now(), None, &mut Fonts::new());
        assert_eq!(boxes.len(), 2);
        let (_, (x, y, w, h), _) = boxes[1];
        assert_eq!(hit(&boxes, x + w / 2.0, y + h / 2.0).map(|s| s.0), Some(9));
        assert!(hit(&boxes, 10.0, 10.0).is_none(), "the rest of the toast lets clicks through");
        let (_, (x0, y0, ..), _) = boxes[0];
        assert_eq!(hit(&boxes, x0 + 1.0, y0 + 1.0).map(|s| s.0), Some(7));
    }

    #[test]
    fn actions_are_buttons_and_the_default_one_is_the_toast_itself() {
        let mut t = toast(3, "x");
        t.actions = vec![("default".into(), "Open".into()), ("reply".into(), "Reply".into())];
        let (_, spots) = render(&[t], Instant::now(), None, &mut Fonts::new());
        let action = |x, y| hit(&spots, x, y).and_then(|s| s.2.clone());
        let button = spots[1].1;
        assert_eq!(action(button.0 + 2.0, button.1 + 2.0).as_deref(), Some("reply"));
        assert_eq!(action(10.0, 10.0).as_deref(), Some("default"));
        let close = spots[0].1;
        assert_eq!(action(close.0 + 2.0, close.1 + 2.0), None, "the cross only dismisses");
    }

    #[test]
    fn battery_warns_once_per_level_and_a_charger_starts_over() {
        assert_eq!([battery_level(50, false), battery_level(20, false), battery_level(10, false), battery_level(5, true)], [0, 1, 2, 0]);
        let (seen, t) = battery_alert(0, 20, false);
        assert_eq!((seen, t.as_ref().map(|t| t.critical)), (1, Some(false)));
        assert!(battery_alert(seen, 18, false).1.is_none(), "the same level is not repeated");
        let (seen, t) = battery_alert(seen, 10, false);
        assert_eq!((seen, t.map(|t| t.critical)), (2, Some(true)));
        let (seen, none) = battery_alert(seen, 12, true);
        assert!(seen == 0 && none.is_none());
        assert!(battery_alert(seen, 15, false).1.is_some(), "after charging, the next drop warns again");
    }

    #[test]
    fn age_reads_now_minutes_hours() {
        assert_eq!([ago(0), ago(59), ago(60), ago(3599), ago(7300)], ["now", "now", "1m", "59m", "2h"]);
    }
}
