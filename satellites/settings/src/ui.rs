//! The settings page: state, layout and drawing, with no Wayland in it so `--dump`
//! and the tests can run it. Every setting lives in one of Seiza's small config
//! files (see `seiza_common::config`); the programs that care read their own.
//! Pages are stars on a thread across the top; each page is cards of rows, and typing searches them all.

use std::collections::HashMap;
use std::time::Instant;

use seiza_common::{
    config,
    draw::{shared_font, Canvas, Text},
    kit::{self, Thread, PILL_W},
    palette::{palette, rgba},
};

const KNOB_SECS: f32 = 0.18; // a toggle's knob sliding across
const PAD: f32 = 30.0; // between the card's edge and its content
const TOP: f32 = 168.0; // where a page's body starts, from the card's top
const FOOT: f32 = 60.0; // the strip under the body
const GAP: f32 = 18.0; // between cards
const MINCOL: f32 = 430.0; // the narrowest a column of cards may get
const ROW: f32 = 58.0; // a row with its control beside the words
const INNER: f32 = 18.0; // between a card's edge and its rows
const UNIT: f32 = 60.0; // one scroll step, in pixels

#[derive(Clone, Copy)]
pub enum Ctl {
    Slider(f32, f32, f32), // min, max, step
    Choice(&'static [&'static str]),
    Toggle,
    Path,
    Button(&'static str),
    Curve,    // the pan curve drawn, read-only
    Swatches, // the palette's colors, read-only
    None,     // no control: a documentation row, all words
}

pub struct Row {
    pub id: &'static str, // "file/key"
    pub label: &'static str,
    pub hint: &'static str,
    pub ctl: Ctl,
    pub default: &'static str,
}

pub struct Card {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

pub struct Page {
    pub name: &'static str,
    pub blurb: &'static str,
    pub cards: Vec<Card>,
}

/// seiza.kdl keeps night warmth in kelvin (lower is redder); the slider shows it as 0..100%, 100% being 2000 K.
fn warmth(kelvin: &str) -> f32 {
    match kelvin.parse::<f32>() {
        Ok(k) if k > 0.0 => ((6500.0 - k) / 45.0).clamp(0.0, 100.0).round(),
        _ => 0.0,
    }
}

/// A slider's value as it is written beside it: idle timers are kept in seconds but read as time.
fn shown(id: &str, val: &str) -> String {
    if id == "night/temp" {
        return match warmth(val) {
            0.0 => "off".into(),
            w => format!("{w}%"),
        };
    }
    match val.parse::<u32>() {
        _ if !id.starts_with("idle/") => val.to_string(),
        Ok(0) => "never".into(),
        Ok(s) if s % 60 == 0 => format!("{} min", s / 60),
        Ok(s) => format!("{s}s"),
        Err(_) => val.to_string(),
    }
}

pub fn pages() -> Vec<Page> {
    let row = |id, label, hint, ctl, default| Row { id, label, hint, ctl, default };
    let tog = |id, label, hint, default| row(id, label, hint, Ctl::Toggle, default);
    let card = |title, rows| Card { title, rows };
    vec![
        Page { name: "look", blurb: "seiza reads a picture and borrows its colors. the sky behind everything lives here too.", cards: vec![
            card("colors", vec![
                row("look/swatches", "the sky now", "the colors every program draws with", Ctl::Swatches, ""),
                row("look/wallpaper", "colors from picture", "wallust reads it", Ctl::Path, ""),
                row("look/random", "surprise me", "one from the same folder", Ctl::Button("random"), ""),
                row("look/slideshow", "slideshow", "minutes between pictures from the same folder, 0 is off", Ctl::Slider(0.0, 1440.0, 5.0), "0"),
                row("look/style", "palette style", "how boldly the picture colors the sky", Ctl::Choice(&["soft", "hard", "comp", "salient"]), "soft"),
                row("look/apply", "borrow the colors", "restarts the bar, the sky and the widgets", Ctl::Button("apply"), ""),
                tog("look/contrast_guard", "keep text readable", "swaps in cream text if a picture is too dim", "1"),
            ]),
            card("type and clock", vec![
                row("look/apps", "apps theme", "dark or light for other programs; some need reopening", Ctl::Choice(&["auto", "dark", "light"]), "auto"),
                row("look/clock", "clock", "24 hours or 12", Ctl::Choice(&["24", "12"]), "24"),
                row("look/font", "font", "for every part of seiza; applies when this closes", Ctl::Path, "Maple Mono NF"),
            ]),
            card("background", vec![
                row("sky/background", "background", "the night sky, or a notebook page that pans and zooms with your windows", Ctl::Choice(&["stars", "dots", "grid", "lines"]), "stars"),
                row("sky/paper", "page", "dark follows the sky's colors; light is cream", Ctl::Choice(&["dark", "light"]), "dark"),
                row("sky/paper_color", "page color", "your own, like #1a1a2e; empty uses the page above", Ctl::Path, ""),
                row("sky/spacing", "spacing", "between the dots or lines, in pixels", Ctl::Slider(16.0, 64.0, 2.0), "32"),
            ]),
            card("night sky", vec![
                row("sky/nebula", "painted sky", "how much cloud the night shows", Ctl::Slider(0.0, 1.0, 0.05), "0.4"),
                tog("sky/shooting", "shooting stars", "now and then", "1"),
                tog("sky/labels", "star names", "in the overview", "1"),
                tog("sky/moon", "moon", "tonight's real phase", "1"),
                row("sky/season", "season", "petals, fireflies, leaves or snow; the moon dresses up too", Ctl::Choice(&["auto", "off", "spring", "summer", "autumn", "winter"]), "auto"),
                row("sky/hemisphere", "hemisphere", "which half auto seasons are for", Ctl::Choice(&["north", "south"]), "north"),
                row("sky/rain", "weather", "auto follows the real sky; on forces rain; rests on battery", Ctl::Choice(&["auto", "on", "off"]), "auto"),
                tog("sky/sounds", "sky sounds", "rain and summer crickets; quiet on battery and under music", "0"),
                row("sky/volume", "sound volume", "how loud the sky is, in percent", Ctl::Slider(0.0, 100.0, 5.0), "40"),
                row("sky/daylight", "time of day", "auto follows the clock; off stays night", Ctl::Choice(&["auto", "off", "dawn", "day", "sunset", "night"]), "auto"),
                tog("sky/threads", "threads", "the lines joining stars in the overview", "1"),
            ]),
        ]},
        Page { name: "windows", blurb: "the frame around a window, and how windows and the camera move. a curve is x1,y1,x2,y2 like css cubic-bezier.", cards: vec![
            card("frame", vec![
                row("frame/radius", "corner roundness", "in pixels", Ctl::Slider(0.0, 32.0, 1.0), "14"),
                row("frame/border", "frame thickness", "in pixels", Ctl::Slider(0.0, 8.0, 1.0), "2"),
                row("frame/glow", "glow", "the bloom behind a window", Ctl::Choice(&["off", "soft", "bright"]), "soft"),
                row("frame/opacity", "window opacity", "percent; makes any app see-through, fullscreen stays solid", Ctl::Slider(30.0, 100.0, 5.0), "100"),
                row("frame/blur", "frosted glass", "blurs the sky behind see-through windows, like a terminal with background_opacity below 1", Ctl::Choice(&["off", "soft", "strong"]), "off"),
            ]),
            card("tiling", vec![
                tog("layout/tile", "tile every star", "super+t flips one star", "0"),
                row("layout/max", "windows per star", "the rest wait outside a tiled star", Ctl::Slider(1.0, 8.0, 1.0), "3"),
                row("layout/gap", "gap", "pixels between tiles and around them", Ctl::Slider(0.0, 64.0, 1.0), "10"),
                row("layout/master", "first window", "its share of the width when others are beside it", Ctl::Slider(0.2, 0.8, 0.05), "0.55"),
            ]),
            card("camera pan", vec![
                row("motion/preview", "the curve", "time goes across, progress goes up; a bump over the top edge is an overshoot", Ctl::Curve, ""),
                row("motion/pan_secs", "pan duration", "how long a pan between altitudes takes", Ctl::Slider(0.1, 2.0, 0.05), "0.35"),
                row("motion/easing", "easing", "how a pan settles", Ctl::Choice(&["drift", "glide", "float", "calm", "bounce"]), "drift"),
                row("motion/curve", "custom curve", "four numbers, like 0.25,0.1,0.25,1; it wins over the easing above", Ctl::Path, ""),
                tog("motion/reduce", "reduce motion", "pans become jumps", "0"),
            ]),
            card("open and close", vec![
                row("motion/open_secs", "open duration", "seconds a window takes to open", Ctl::Slider(0.05, 2.0, 0.05), "0.3"),
                row("motion/open_curve", "open curve", "bounce is expressiveFastSpatial", Ctl::Choice(&["emphasizedDecel", "expressiveFastSpatial", "expressiveSlowSpatial"]), "expressiveFastSpatial"),
                row("motion/close_secs", "close duration", "seconds a window takes to close", Ctl::Slider(0.05, 2.0, 0.05), "0.2"),
                row("motion/close_curve", "close curve", "how a closing window leaves", Ctl::Choice(&["emphasizedAccel", "menu_accel", "standardDecel"]), "emphasizedAccel"),
            ]),
        ]},
        Page { name: "bar", blurb: "the bar at the top and the panel at the side.", cards: vec![
            card("what it shows", vec![
                tog("bar/date", "date", "next to the clock", "1"),
                tog("bar/autohide", "hide the bar", "until the pointer touches the top edge", "0"),
                tog("bar/stats", "system stats", "cpu and ram", "1"),
                tog("bar/volume", "volume", "the speaker level", "1"),
                tog("bar/battery", "battery", "only where there is one", "1"),
                tog("bar/net", "network", "network and bluetooth", "1"),
                tog("bar/dots", "star dots", "one per star; click to fly there", "1"),
                tog("bar/media", "now playing", "click to play or pause", "1"),
                tog("bar/quick", "quick buttons", "screenshot and microphone", "1"),
                tog("bar/weather", "weather", "the temperature (asks wttr.in)", "0"),
            ]),
            card("monitors", vec![
                tog("bar/screens", "on every screen", "other monitors too; tray icons stay on the main one", "1"),
            ]),
            card("side panel", vec![
                tog("panel/weather", "weather", "a card with the temperature (asks wttr.in)", "0"),
                tog("panel/calendar", "calendar", "this month, today lit", "0"),
                row("panel/corner", "hot corner", "rest the pointer there to open the panel", Ctl::Choice(&["top-right", "top-left", "bottom-right", "bottom-left", "off"]), "top-right"),
                row("panel/dwell", "corner delay", "milliseconds the pointer rests there first", Ctl::Slider(0.0, 2000.0, 50.0), "150"),
            ]),
        ]},
        Page { name: "widgets", blurb: "the cards that live on the sky.", cards: vec![
            card("on the sky", vec![
                tog("widgets/clock", "clock", "the time, and the moon's phase", "1"),
                tog("widgets/calendar", "calendar", "this month", "1"),
                tog("widgets/system", "system", "cpu, ram and temperature", "1"),
                tog("widgets/media", "media", "what is playing, from any MPRIS player", "1"),
                tog("widgets/weather", "weather", "from wttr.in; set the city below", "0"),
                tog("widgets/agenda", "agenda", "next events; set the calendar below", "0"),
                tog("widgets/updates", "updates", "pacman and yay updates waiting; click the card to upgrade", "0"),
                tog("widgets/voyager", "voyager 1", "how far it is from us now, worked out offline", "0"),
                tog("widgets/pomodoro", "pomodoro", "25 minute focus timer with breaks", "0"),
            ]),
            card("weather", vec![
                row("weather/place", "city", "like Lisbon; empty guesses from your address", Ctl::Path, ""),
                row("weather/units", "units", "degrees C or F", Ctl::Choice(&["metric", "imperial"]), "metric"),
            ]),
            card("calendar", vec![
                row("calendar/source", "calendar", "an .ics file, or a calendar's private link", Ctl::Path, ""),
            ]),
        ]},
        Page { name: "screens", blurb: "the monitors: where they are and how they look.", cards: vec![
            card("size", vec![
                row("screen/scale", "scale", "bigger text and windows, for sharp high-resolution screens", Ctl::Choice(&["1", "1.25", "1.5", "1.75", "2"]), "1"),
            ]),
            card("second screen", vec![
                row("screen/side", "it sits on the", "which side of the main screen the other monitor is on", Ctl::Choice(&["left", "right"]), "right"),
                row("screen/refresh", "refresh rate", "max runs each monitor as fast as it can", Ctl::Choice(&["preferred", "max"]), "preferred"),
            ]),
            card("screen corners", vec![
                row("frame/screen", "screen corners", "round the display itself, 0 is off", Ctl::Slider(0.0, 48.0, 1.0), "22"),
            ]),
            card("night light", vec![
                tog("night/enabled", "night light", "warms the screens on the schedule below", "1"),
                row("night/temp", "warmth", "how warm the screens get on the schedule, 0 is off", Ctl::Slider(0.0, 100.0, 5.0), "0"),
                row("night/from", "warms from", "as HH:MM", Ctl::Path, "20:00"),
                row("night/to", "cools from", "as HH:MM", Ctl::Path, "07:00"),
            ]),
            card("when you are away", vec![
                row("idle/dim", "dim the screen", "after this long without input", Ctl::Slider(0.0, 3600.0, 60.0), "0"),
                row("idle/lock", "lock", "after this long without input", Ctl::Slider(0.0, 3600.0, 60.0), "0"),
                row("idle/off", "screens off", "after this long without input", Ctl::Slider(0.0, 3600.0, 60.0), "0"),
            ]),
        ]},
        Page { name: "input", blurb: "the touchpad, the mouse, the keyboard and the keys.", cards: vec![
            card("pointer", vec![
                tog("input/tap", "tap to click", "tap a touchpad to click", "1"),
                tog("input/disable_while_typing", "ignore touchpad while typing", "so a resting palm does not move the cursor", "1"),
                tog("input/left_handed", "left handed", "swap the left and right buttons", "0"),
                tog("input/natural_scroll", "touchpad natural scrolling", "content follows the fingers", "0"),
                tog("input/mouse_natural", "mouse natural scrolling", "reverse the mouse wheel too", "0"),
                row("input/accel", "pointer speed", "-1 is slowest, 1 is fastest, 0 is the default", Ctl::Slider(-1.0, 1.0, 0.05), "0"),
            ]),
            card("keyboard", vec![
                row("input/repeat_rate", "key repeat rate", "keys per second while a key is held", Ctl::Slider(1.0, 100.0, 1.0), "25"),
                row("input/repeat_delay", "key repeat delay", "milliseconds before a held key repeats", Ctl::Slider(100.0, 2000.0, 50.0), "600"),
                row("keyboard/layout", "layouts", "codes like pt,us; press enter to save, super+space switches", Ctl::Path, ""),
            ]),
            card("key bindings", vec![
                row("keys/help", "show all bindings", "asks seiza to list them", Ctl::Button("show"), ""),
                row("keys/reload", "reload keys", "after editing the file", Ctl::Button("reload"), ""),
            ]),
        ]},
        Page { name: "apps", blurb: "Yoru, the launcher and the music player.", cards: vec![
            card("yoru", [
                tog("yoru/lines", "Yoru's lines", "the little quips on the lock screen and launcher", "1"),
                tog("yoru/confirm", "confirm power actions", "press twice to shut down or log out", "1"),
            ].into_iter().chain(has_ysh().then(|| row("ysh/voice", "ysh voice", "how much Yoru says in the shell: nothing, hi and bye, or everything", Ctl::Choice(&["off", "quiet", "full"]), "full"))).collect()),
            card("launcher", vec![
                row("launcher/style", "launcher look", "a list, or apps as stars", Ctl::Choice(&["list", "stars"]), "list"),
                row("launcher/search", "web search", "what a query that is no app asks", Ctl::Choice(&["duckduckgo", "google", "startpage", "brave"]), "duckduckgo"),
                row("launcher/terminal", "terminal", "runs apps that want one; kitty if empty", Ctl::Path, ""),
                row("scratch/cmd", "dropdown terminal", "its app id must be seiza-scratch; kitty if empty", Ctl::Path, ""),
            ]),
            card("wonder", vec![
                tog("wonder/lyrics", "lyrics", "look up synced lyrics for the song that plays", "1"),
                tog("wonder/autoplay", "autoplay", "when the queue runs out, keep going with similar songs", "1"),
                row("wonder/results", "search results", "how many songs a search lists", Ctl::Slider(3.0, 20.0, 1.0), "5"),
                row("wonder/open_as", "opens as", "the whole window, or the small pill", Ctl::Choice(&["window", "pill"]), "window"),
                row("wonder/cache_gb", "music cache", "gigabytes of songs kept for instant replays, the oldest go first", Ctl::Slider(1.0, 20.0, 1.0), "2"),
            ]),
        ]},
        docs_page(),
    ]
}

/// The documentation page: the commands, the words Seiza uses, config recipes, every option and every file,
/// as cards of rows with no control (they are found by the search like any setting).
/// shortcut: the titles and ids are built at run time and leaked, once, because `Row` holds `&'static str`;
/// this program lives for one visit, so that is a few kilobytes until it closes.
fn docs_page() -> Page {
    use seiza_common::docs;
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let n = std::cell::Cell::new(0); // numbers the rows across the whole page, so no two share an id
    let row = |label: &'static str, hint: &'static str| {
        n.set(n.get() + 1);
        Row { id: leak(format!("doc/{}", n.get())), label, hint, ctl: Ctl::None, default: "" }
    };
    let mut cards = vec![];
    for (kind, set) in [("commands", docs::COMMANDS), ("guide", docs::GUIDE), ("recipes", docs::RECIPES)] {
        for (title, rows) in set {
            cards.push(Card { title: leak(format!("{kind} \u{b7} {title}")), rows: rows.iter().map(|(a, b)| row(a, b)).collect() });
        }
    }
    for (section, rows) in docs::options_cards() {
        cards.push(Card { title: leak(format!("options \u{b7} {section}")), rows: rows.into_iter().map(|(a, b)| row(leak(a), leak(b))).collect() });
    }
    for (title, rows) in docs::FILES {
        cards.push(Card { title: leak(format!("files \u{b7} {title}")), rows: rows.iter().map(|(a, b)| row(a, b)).collect() });
    }
    Page { name: "documentation", blurb: "how Seiza works: the commands, the words it uses, recipes for the config file, every option and every file.", cards }
}

/// ysh reads YSH_VOICE from its own config file, so that is where the setting lives.
fn ysh_rc() -> std::path::PathBuf {
    let dir = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
    std::path::PathBuf::from(dir).join("ysh/config.ysh")
}

/// Whether yorushell is set up here. The Oils shell is also called ysh, but reads neither of these.
fn has_ysh() -> bool {
    ysh_rc().exists() || std::env::var("HOME").is_ok_and(|h| std::path::Path::new(&h).join(".yshrc").exists())
}

/// The value of the `export YSH_VOICE=` line, if the file has one.
fn ysh_voice(text: &str) -> Option<&str> {
    text.lines().find_map(|l| l.trim().strip_prefix("export YSH_VOICE=")).map(|v| v.trim_matches(['"', '\'']))
}

/// `text` with its YSH_VOICE line set to `val` (added at the end if missing); every other line stays.
fn with_voice(text: &str, val: &str) -> String {
    let line = format!("export YSH_VOICE={val}");
    let mut done = false;
    let mut out: Vec<String> = text.lines().map(|l| if l.trim().starts_with("export YSH_VOICE=") { done = true; line.clone() } else { l.to_string() }).collect();
    if !done {
        out.push(line);
    }
    out.join("\n") + "\n"
}

const WIDGET_NAMES: [&str; 9] = ["clock", "calendar", "system", "media", "weather", "agenda", "updates", "voyager", "pomodoro"];

/// The widgets file for the cards that are switched on, in the fixed order.
pub fn widgets_file(on: impl Fn(&str) -> bool) -> String {
    WIDGET_NAMES.iter().filter(|n| on(n)).map(|n| format!("{n}\n")).collect()
}

/// wallust's palette for the style chips.
pub fn style_palette(style: &str) -> &'static str {
    match style {
        "hard" => "harddark",
        "comp" => "darkcomp",
        "salient" => "saliencedark",
        _ => "dark",
    }
}

fn seed() -> usize {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize)
}

/// A picture from the folder `path` is in (or is), chosen by `seed`; ~/Pictures if `path` is empty.
pub fn random_picture(path: &str, seed: usize) -> Option<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let path = if path.trim().is_empty() { format!("{home}/Pictures") } else { path.trim().replace('~', &home) };
    let p = std::path::Path::new(&path);
    let dir = if p.is_dir() { p } else { p.parent()? };
    let mut pics: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|f| f.extension().and_then(|x| x.to_str()).is_some_and(|x| ["jpg", "jpeg", "png", "webp"].contains(&x.to_lowercase().as_str())))
        .collect();
    pics.sort();
    pics.get(seed.checked_rem(pics.len())?).map(|f| f.to_string_lossy().into_owned())
}

/// A small preview of the picture at `path`, via ImageMagick if it is there; None if not.
fn thumbnail(path: &str) -> Option<(usize, usize, Vec<u32>)> {
    let path = path.trim().replace('~', &std::env::var("HOME").unwrap_or_default());
    let out = std::process::Command::new("magick").args([&format!("{path}[0]"), "-resize", "96x54^", "-gravity", "center", "-extent", "96x54", "ppm:-"]).output().ok()?;
    let nl = out.stdout.iter().enumerate().filter(|(_, b)| **b == b'\n').nth(2)?.0 + 1; // "P6\n96 54\n255\n"
    let (w, h) = (96, 54);
    let px = out.stdout.get(nl..nl + w * h * 3)?;
    Some((w, h, px.chunks(3).map(|c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect()))
}

type Rect = (f32, f32, f32, f32); // x, y, w, h

/// Where a row's first line of hint sits: under its label, or at the label's place if it has none.
fn hint_y(r: &Row) -> f32 {
    if r.label.is_empty() { 25.0 } else { 44.0 }
}

/// One row, placed: where it is and where its control is, relative to the page body.
struct Placed {
    id: &'static str,
    ctl: Ctl,
    label: &'static str,
    lines: Vec<String>, // the hint, wrapped
    hint_y: f32,        // where its first line sits, from the row's top
    row: Rect,
    ctl_box: Rect,
    first: bool,
    thumb: bool, // a picture preview sits under the words
}

struct Layout {
    cards: Vec<(String, Rect)>,
    rows: Vec<Placed>,
    total: f32, // the tallest column, scrolled or not
}

/// The cards to show: the page's own, or, while searching, the rows of every page that match all the words
/// typed (one card per card that has any).
fn view<'a>(pages: &'a [Page], page: usize, query: &str) -> Vec<(String, Vec<&'a Row>)> {
    if query.trim().is_empty() {
        return pages[page].cards.iter().map(|c| (c.title.to_string(), c.rows.iter().collect())).collect();
    }
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(String::from).collect();
    let mut out = vec![];
    for p in pages {
        for c in &p.cards {
            let rows: Vec<&Row> = c
                .rows
                .iter()
                .filter(|r| {
                    let hay = format!("{} {} {} {}", p.name, c.title, r.label, r.hint).to_lowercase();
                    words.iter().all(|w| hay.contains(w.as_str()))
                })
                .collect();
            if !rows.is_empty() {
                out.push((format!("{} \u{b7} {}", p.name, c.title), rows));
            }
        }
    }
    out
}

/// How big a control is (a slider's width is whatever its row leaves).
fn ctl_size(ctl: Ctl, t13: &mut Text) -> (f32, f32) {
    match ctl {
        Ctl::Slider(..) => (0.0, 24.0),
        Ctl::Choice(opts) => (opts.iter().map(|o| t13.width(o) + 30.0).sum::<f32>() + 8.0, 34.0),
        Ctl::Toggle => (50.0, 28.0),
        Ctl::Path => (300.0, 36.0),
        Ctl::Button(t) => ((t13.width(t) + 44.0).max(90.0), 34.0),
        Ctl::Swatches => (6.0 * 30.0, 24.0),
        Ctl::Curve => (200.0, 100.0),
        Ctl::None => (0.0, 0.0),
    }
}

/// The room around each word of a segmented choice `w` wide: 30, or less where the card is narrow.
fn segment_pad(opts: &[&str], w: f32, t13: &mut Text) -> f32 {
    (w - 8.0 - opts.iter().map(|o| t13.width(o)).sum::<f32>()) / opts.len() as f32
}

/// Deal `view` into columns (as many as are wide enough, in order, each card into the shortest) and place
/// every row, scrolled by `scroll` pixels. A control sits beside its words; sliders and wide choices go under.
fn layout(view: &[(String, Vec<&Row>)], t15: &mut Text, t13: &mut Text, thumb: bool, cw: f32, scroll: f32) -> Layout {
    let cols = if cw >= 2.0 * MINCOL + GAP { 2 } else { 1 };
    let col_w = (cw - GAP * (cols - 1) as f32) / cols as f32;
    let inner = col_w - 2.0 * INNER;
    // per row: (control under the words, its height, control size, hint lines)
    type Shape = (bool, f32, (f32, f32), Vec<String>);
    let shapes: Vec<Vec<Shape>> = view
        .iter()
        .map(|(_, rows)| {
            rows.iter()
                .map(|r| {
                    let (mut w, h) = ctl_size(r.ctl, t13);
                    let label_w = t15.width(r.label);
                    if matches!(r.ctl, Ctl::Path) {
                        w = w.min(inner - label_w - 24.0).max(120.0); // a text field gives way to its label
                    }
                    let crowded = !matches!(r.ctl, Ctl::Path) && label_w + w + 24.0 > inner;
                    // a field that would squeeze its hint into a sliver goes under the words instead
                    let squeezed = matches!(r.ctl, Ctl::Path) && inner - w - 16.0 < t13.width(r.hint).min(240.0);
                    let under = matches!(r.ctl, Ctl::Slider(..) | Ctl::Curve) || (matches!(r.ctl, Ctl::Choice(_)) && w > inner * 0.35) || crowded || squeezed;
                    let words_only = matches!(r.ctl, Ctl::None);
                    let lines = kit::wrap(t13, r.hint, if under || words_only { inner } else { inner - w - 16.0 });
                    let mut rh = if under { 58.0 + h + 12.0 } else { ROW } + 16.0 * (lines.len() - 1) as f32;
                    if words_only {
                        rh = hint_y(r) + 16.0 * (lines.len() - 1) as f32 + 14.0; // the words, and a little air under them
                    }
                    if thumb && r.id == "look/wallpaper" {
                        rh += 62.0;
                    }
                    (under, rh, (w, h), lines)
                })
                .collect()
        })
        .collect();
    let heights: Vec<f32> = shapes.iter().map(|rows| kit::CARD_HEAD + rows.iter().map(|s| s.1).sum::<f32>() + 4.0).collect();
    let mut used = vec![0.0f32; cols];
    let mut out = Layout { cards: vec![], rows: vec![], total: 0.0 };
    for (i, (title, rows)) in view.iter().enumerate() {
        let c = (0..cols).min_by(|&a, &b| used[a].total_cmp(&used[b])).unwrap_or(0);
        let (x, top) = (c as f32 * (col_w + GAP), used[c] - scroll);
        used[c] += heights[i] + GAP;
        out.cards.push((title.clone(), (x, top, col_w, heights[i])));
        let mut ry = top + kit::CARD_HEAD;
        for (k, r) in rows.iter().enumerate() {
            let (under, rh, (w, h), lines) = shapes[i][k].clone();
            let cy = ry + 58.0 + 16.0 * (lines.len() - 1) as f32; // under every line of the hint
            let ctl_box = if matches!(r.ctl, Ctl::Slider(..)) {
                (x + INNER + 62.0, cy, inner - 62.0, h)
            } else if under {
                (x + INNER, cy, w.min(inner), h) // a wide choice gives up segment padding
            } else {
                (x + col_w - INNER - w, ry + (ROW - h) / 2.0, w, h)
            };
            out.rows.push(Placed { id: r.id, ctl: r.ctl, label: r.label, lines, hint_y: hint_y(r), row: (x, ry, col_w, rh), ctl_box, first: k == 0, thumb: thumb && r.id == "look/wallpaper" });
            ry += rh;
        }
    }
    out.total = used.iter().cloned().fold(0.0, f32::max);
    out
}

pub struct Ui {
    pages: Vec<Page>,
    pub page: usize,
    scroll: f32,       // pixels scrolled off the top of the body
    query: String,     // what is typed in the search pill
    pub values: HashMap<&'static str, String>,
    pub focus: Option<&'static str>, // the text field being typed into, or the slider being dragged
    pub msg: String,
    pub restart: Vec<&'static str>, // programs to restart when the page closes
    thumb: Option<(usize, usize, Vec<u32>)>,
    hover: Option<usize>, // the page star under the pointer
    glide: kit::Glide,    // the big star moving to another page
    knobs: HashMap<&'static str, Instant>, // toggles that were just flipped
    stale: bool,         // what is in `content` is out of date
    content: Option<Canvas>,
    back: Option<Canvas>, // the card's plate
    body: Option<Canvas>, // the page's body: `base` plus the controls
    base: Option<Canvas>, // the body without its controls; they are the only thing a drag or a knob changes
    body_stale: bool,     // `base` is out of date
    ctl_stale: bool,      // `body` is out of date, `base` is fine
    w: f32, // the card's size: most of the screen
    h: f32,
    t22: Text,
    t15: Text,
    t13: Text,
}

/// What a click or key asks the outside world to do after the state changed.
pub enum Effect {
    None,
    ReloadConfig,
    ApplyColors,
    Run(&'static str),
}

/// Every code must be a layout in xkb's list (`rules/evdev.lst`, section `! layout`); the first bad one is named with the closest match.
/// shortcut: plain layout codes only, no variants like us(dvorak); an unreadable list accepts nothing.
fn check_layouts(codes: &[String], evdev: &str) -> Result<(), String> {
    let known: Vec<(&str, &str)> = evdev.lines().skip_while(|l| l.trim() != "! layout").skip(1).take_while(|l| !l.trim().is_empty())
        .filter_map(|l| l.trim().split_once(char::is_whitespace)).map(|(c, n)| (c, n.trim())).collect();
    if codes.is_empty() {
        return Err("type at least one layout, like us".into());
    }
    for c in codes {
        if known.iter().any(|k| k.0 == c) {
            continue;
        }
        let best = known.iter().min_by_key(|k| edit_distance(c, k.0).min(edit_distance(c, &k.1.to_lowercase()) + 1));
        return Err(match best {
            Some(b) => format!("no layout `{c}`, closest is {} ({})", b.0, b.1),
            None => format!("no layout `{c}`, and xkb's list could not be read"),
        });
    }
    Ok(())
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = std::mem::replace(&mut row[0], i + 1);
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + (ca != *cb) as usize).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

impl Ui {
    pub fn new() -> Ui {
        let pages = pages();
        let mut values = HashMap::new();
        let widgets = std::fs::read_to_string(config::path("widgets")).ok();
        for r in pages.iter().flat_map(|p| p.cards.iter().flat_map(|c| &c.rows)).filter(|r| !matches!(r.ctl, Ctl::None)) {
            let v = match (r.id.split_once('/'), &widgets) {
                (Some(("widgets", name)), Some(text)) => if text.lines().any(|l| l.trim() == name) { "1" } else { "0" }.to_string(),
                (Some(("ysh", _)), _) => ysh_voice(&std::fs::read_to_string(ysh_rc()).unwrap_or_default()).unwrap_or(r.default).to_string(),
                (Some((file, key)), _) if file != "widgets" && matches!(r.ctl, Ctl::Toggle) => if config::flag(file, key, r.default == "1") { "1" } else { "0" }.to_string(),
                (Some((file, key)), _) if file != "widgets" => config::get(file, key).unwrap_or_else(|| r.default.to_string()),
                _ => r.default.to_string(),
            };
            values.insert(r.id, v);
        }
        let font = shared_font();
        let mut ui = Ui {
            pages,
            page: 0,
            scroll: 0.0,
            query: String::new(),
            values,
            focus: None,
            msg: "most apply at once  \u{b7}  the sky and the cards when this closes".into(),
            restart: vec![],
            thumb: None,
            hover: None,
            glide: kit::Glide::default(),
            knobs: HashMap::new(),
            stale: true,
            content: None,
            back: None,
            body: None,
            base: None,
            body_stale: true,
            ctl_stale: true,
            w: 1200.0,
            h: 740.0,
            t22: Text::new(font.clone(), 24.0),
            t15: Text::new(font.clone(), 15.0),
            t13: Text::new(font, 13.0),
        };
        ui.load_thumb();
        ui
    }

    pub fn load_thumb(&mut self) {
        self.thumb = Some(self.values["look/wallpaper"].as_str()).filter(|p| !p.trim().is_empty()).and_then(thumbnail);
        self.stale = true;
        self.body_stale = true;
    }

    fn cw(&self) -> f32 {
        self.w - 2.0 * PAD
    }

    fn body_h(&self) -> f32 {
        self.h - TOP - FOOT
    }

    /// Size the card to the screen: most of it, so the desktop still shows around it.
    fn fit(&mut self, w: f32, h: f32) {
        self.w = (w * 0.78).clamp(1000.0, 1500.0).min(w - 40.0);
        self.h = (h * 0.82).clamp(640.0, 880.0).min(h - 40.0);
    }

    /// The card sits a little below the middle, under the bar.
    fn origin(&self, w: f32, h: f32) -> (f32, f32) {
        (((w - self.w) / 2.0).round(), ((h - self.h) / 2.0 + 18.0).round())
    }

    /// The row of page stars, on its own line under the title and the search pill.
    fn thread(&self, ox: f32, oy: f32) -> Thread {
        Thread::new(ox + PAD, ox + self.w - PAD, oy + 82.0, self.pages.len())
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn lay(&mut self) -> Layout {
        let (cw, thumb, scroll) = (self.cw(), self.thumb.is_some(), self.scroll);
        let view = view(&self.pages, self.page, &self.query);
        layout(&view, &mut self.t15, &mut self.t13, thumb, cw, scroll)
    }

    /// Scroll by `d` steps (wheel, arrows, PageUp/PageDown); a page that fits stays put.
    pub fn scroll_by(&mut self, d: f32) {
        let max = (self.lay().total - self.body_h()).max(0.0);
        self.scroll = (self.scroll + d * UNIT).clamp(0.0, max);
        self.stale = true;
        self.body_stale = true;
    }

    pub fn go(&mut self, page: usize) {
        let page = page.min(self.pages.len() - 1);
        if page != self.page {
            self.glide.start(self.glide.pos(self.page));
        }
        self.page = page;
        self.query.clear();
        self.scroll = 0.0;
        self.stale = true;
        self.body_stale = true;
    }

    /// True while a frame is still owed: the star is moving, or what is shown is out of date.
    pub fn pending(&self) -> bool {
        self.stale
    }

    /// The pointer moved to `at` (None: it left); true if the highlight changed and a redraw is due.
    pub fn hover(&mut self, at: Option<(f32, f32)>, w: f32, h: f32) -> bool {
        self.fit(w, h);
        let (ox, oy) = self.origin(w, h);
        let now = at.and_then(|(x, y)| self.thread(ox, oy).hit(x, y));
        let changed = std::mem::replace(&mut self.hover, now) != now;
        self.stale |= changed;
        changed
    }

    /// Whether a toggle shows as on. The night light does nothing at zero warmth, so it shows off there.
    fn is_on(&self, id: &str) -> bool {
        self.values[id] == "1" && !(id == "night/enabled" && self.values["night/temp"].parse() == Ok(0.0))
    }

    pub fn set(&mut self, id: &'static str, val: String) -> Effect {
        self.values.insert(id, val.clone());
        self.stale = true;
        self.ctl_stale = true;
        if id == "night/enabled" && val == "1" && self.values["night/temp"].parse() == Ok(0.0) {
            self.set("night/temp", "3400".into()); // switched on with no warmth would do nothing
        }
        let (file, key) = id.split_once('/').unwrap();
        let saved = match file {
            "widgets" => {
                let text = widgets_file(|n| self.values.get(format!("widgets/{n}").as_str()).is_some_and(|v| v == "1"));
                std::fs::create_dir_all(config::path("widgets").parent().unwrap()).and_then(|_| std::fs::write(config::path("widgets"), text))
            }
            "look" if matches!(key, "apply" | "random") => Ok(()),
            "keys" => Ok(()),
            "keyboard" => Ok(()), // the layout list is checked and saved on Enter, see commit_layout
            "ysh" => {
                let rc = ysh_rc();
                config::read_to_edit(&rc).and_then(|text| std::fs::write(&rc, with_voice(&text, &val)))
            }
            _ => {
                // the compositor reads these from seiza.kdl only, so there has to be one
                let kdl = config::path("seiza.kdl");
                if matches!(file, "layout" | "night" | "idle" | "panel" | "input" | "screen") && !kdl.exists() {
                    let _ = std::fs::create_dir_all(kdl.parent().unwrap()).and_then(|_| std::fs::write(&kdl, ""));
                }
                config::set(file, key, &val)
            }
        };
        self.msg = match saved {
            Ok(()) => "saved..".into(),
            Err(e) => format!("couldn't save: {e}"),
        };
        let restart: &[&'static str] = match file {
            "sky" => &["seiza-starfield"],
            "widgets" | "calendar" => &["seiza-widgets"],
            "weather" => &["seiza-bar", "seiza-widgets"],
            "look" if key == "font" => &["seiza-bar", "seiza-widgets", "seiza-starfield", "seiza-osd", "seiza-notify", "seiza-polkit"],
            "bar" => &["seiza-bar"],
            "look" if matches!(key, "clock" | "contrast_guard") => &["seiza-bar", "seiza-widgets", "seiza-starfield", "seiza-osd"],
            _ => &[],
        };
        for p in restart {
            if !self.restart.contains(p) {
                self.restart.push(p);
            }
        }
        match file {
            "look" if key == "random" => match random_picture(&self.values["look/wallpaper"], seed()) {
                Some(p) => {
                    self.values.insert("look/wallpaper", p);
                    Effect::ApplyColors
                }
                None => {
                    self.msg = "no pictures in that folder..".into();
                    Effect::None
                }
            },
            "motion" | "frame" | "input" | "screen" | "layout" | "night" | "idle" | "panel" => Effect::ReloadConfig,
            "keys" if key == "help" => Effect::Run("seiza help"),
            "keys" => Effect::ReloadConfig,
            "look" if key == "apply" => Effect::ApplyColors,
            _ => Effect::None,
        }
    }

    /// A slider's value for a pointer at body x `bx`.
    fn slide(&mut self, p: &Placed, bx: f32) -> Effect {
        let Ctl::Slider(min, max, step) = p.ctl else { return Effect::None };
        let (cx, _, cw, _) = p.ctl_box;
        let t = ((bx - cx) / cw).clamp(0.0, 1.0);
        let v = ((min + (max - min) * t) / step).round() * step;
        let v = if p.id == "night/temp" && v > 0.0 { 6500.0 - v * 45.0 } else { v }; // percent back to kelvin
        self.set(p.id, if step.fract() == 0.0 { format!("{v}") } else { format!("{v:.2}") })
    }

    /// A press (or drag) at a screen point.
    pub fn press(&mut self, x: f32, y: f32, w: f32, h: f32, dragging: bool) -> Effect {
        self.fit(w, h);
        let (ox, oy) = self.origin(w, h);
        if dragging {
            // a slider stays under the pointer even when the pointer leaves it
            let Some(id) = self.focus else { return Effect::None };
            let lay = self.lay();
            return match lay.rows.iter().find(|p| p.id == id) {
                Some(p) => self.slide(p, x - ox - PAD),
                None => Effect::None,
            };
        }
        self.focus = None;
        if let Some(i) = self.thread(ox, oy).hit(x, y) {
            self.go(i);
            return Effect::None;
        }
        let (bx, by) = (x - ox - PAD, y - oy - TOP);
        if by < 0.0 || by > self.body_h() {
            return Effect::None;
        }
        let lay = self.lay();
        for p in lay.rows.iter().filter(|p| !matches!(p.ctl, Ctl::None)) {
            let (cx, cy, cw, ch) = p.ctl_box;
            if !(bx >= cx - 6.0 && bx < cx + cw + 6.0 && by >= cy - 6.0 && by < cy + ch + 6.0) {
                continue;
            }
            return match p.ctl {
                Ctl::Slider(..) => {
                    self.focus = Some(p.id); // dragging stays on this slider
                    self.slide(p, bx)
                }
                Ctl::Choice(opts) => {
                    let mut sx = cx + 4.0;
                    let mut pick = opts[opts.len() - 1];
                    let pad = segment_pad(opts, cw, &mut self.t13);
                    for o in opts {
                        let sw = self.t13.width(o) + pad;
                        if bx < sx + sw {
                            pick = o;
                            break;
                        }
                        sx += sw;
                    }
                    self.set(p.id, pick.to_string())
                }
                Ctl::Toggle => {
                    let on = self.is_on(p.id);
                    self.knobs.insert(p.id, Instant::now());
                    self.set(p.id, if on { "0" } else { "1" }.into())
                }
                Ctl::Path => {
                    self.focus = Some(p.id);
                    self.stale = true;
                    self.ctl_stale = true;
                    Effect::None
                }
                Ctl::Button(_) => self.set(p.id, "1".into()),
                Ctl::Swatches | Ctl::Curve | Ctl::None => Effect::None,
            };
        }
        Effect::None
    }

    pub fn release(&mut self) {
        let slider = |id: &str| self.pages.iter().flat_map(|p| p.cards.iter().flat_map(|c| &c.rows)).any(|r| r.id == id && matches!(r.ctl, Ctl::Slider(..)));
        if self.focus.is_some_and(slider) {
            self.focus = None;
        }
    }

    /// Typing goes into the focused text field, else into the search.
    pub fn type_text(&mut self, s: &str) {
        if let Some(id) = self.focus {
            self.values.get_mut(id).unwrap().push_str(s);
            let v = self.values[id].clone();
            self.set(id, v);
        } else {
            self.query.push_str(s);
            self.query_changed();
        }
    }

    pub fn backspace(&mut self) {
        if let Some(id) = self.focus {
            self.values.get_mut(id).unwrap().pop();
            let v = self.values[id].clone();
            self.set(id, v);
        } else if self.query.pop().is_some() {
            self.query_changed();
        }
    }

    /// The pan's eased progress at time p, as seiza computes it: a custom curve wins, then the named easing.
    fn pan_ease(&self, p: f32) -> f32 {
        let v = |k: &str| self.values.get(k).map(String::as_str).unwrap_or("");
        match (seiza_common::conf::parse_curve(v("motion/curve")), v("motion/easing")) {
            (Some(c), _) => seiza_common::conf::bezier(c, p),
            (None, "glide") => p * p * (3.0 - 2.0 * p),
            (None, "float") => 0.5 - 0.5 * (std::f32::consts::PI * p).cos(),
            (None, e) => match seiza_common::conf::parse_curve(e) {
                Some(c) => seiza_common::conf::bezier(c, p),
                None => 1.0 - (1.0 - p).powi(3), // drift
            },
        }
    }

    /// Enter in the layouts field: save the list when every code exists, else say which one doesn't and the closest.
    pub fn commit_layout(&mut self) -> Effect {
        let list: Vec<String> = self.values["keyboard/layout"].split(',').map(|c| c.trim().to_lowercase()).filter(|c| !c.is_empty()).collect();
        match check_layouts(&list, &std::fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").unwrap_or_default()) {
            Ok(()) => {
                let joined = list.join(",");
                self.values.insert("keyboard/layout", joined.clone());
                self.msg = match config::set("keyboard", "layout", &joined) {
                    Ok(()) => "saved..".into(),
                    Err(e) => format!("couldn't save: {e}"),
                };
                self.stale = true;
                self.ctl_stale = true;
                Effect::ReloadConfig
            }
            Err(m) => {
                self.msg = m;
                self.stale = true;
                Effect::None
            }
        }
    }

    fn query_changed(&mut self) {
        self.scroll = 0.0;
        self.stale = true;
        self.body_stale = true;
    }

    /// Esc: leave the text field, else empty the search. False if there was nothing to leave: the caller closes.
    pub fn escape(&mut self) -> bool {
        let had = self.focus.take().is_some() || !self.query.is_empty();
        self.query.clear();
        if had {
            self.query_changed();
        }
        had
    }

    /// The frame at visibility `e` (0 = gone, 1 = fully there): the card rises from below while it fades in.
    pub fn render(&mut self, w: usize, h: usize, e: f32) -> Canvas {
        self.fit(w as f32, h as f32);
        let knobs = self.knobs.values().any(|t| t.elapsed().as_secs_f32() < KNOB_SECS);
        if knobs {
            self.ctl_stale = true; // the body is cached: a moving knob needs its controls redrawn
        } else {
            self.knobs.clear();
        }
        let g = self.glide.active() || knobs;
        if self.stale || g || self.content.as_ref().is_none_or(|c| c.w != w || c.h != h) {
            self.content = Some(self.draw_card(w, h));
            self.stale = g; // a glide that was still going when this was drawn owes one more frame
            if !g {
                self.glide.clear();
            }
        }
        let oy = self.origin(w as f32, h as f32).1;
        kit::appear(self.content.as_ref().expect("drawn above"), e, (oy as usize).saturating_sub(24)..(oy + self.h) as usize + 24)
    }

    fn draw_card(&mut self, w: usize, h: usize) -> Canvas {
        let p = palette();
        let (ox, oy) = self.origin(w as f32, h as f32);
        if self.back.as_ref().is_none_or(|b| b.w != w || b.h != h) {
            let mut b = kit::window_plate(w, h, (ox, oy), (self.w, self.h), FOOT);
            self.t22.draw(&mut b, ox + PAD, oy + 46.0, "settings", rgba(p.text, 0.95));
            self.back = Some(b);
        }
        let mut cv = self.back.clone().expect("made above");
        let names: Vec<&str> = self.pages.iter().map(|p| p.name).collect();
        let (pos, hover) = (if self.searching() { -9.0 } else { self.glide.pos(self.page) }, self.hover); // no big star while searching
        // the thread draws the stars; the names go on one baseline here, not bobbing with the wave
        let thread = self.thread(ox, oy);
        thread.draw(&mut cv, &mut self.t13, &vec![""; names.len()], pos, hover);
        for (i, name) in names.iter().enumerate() {
            let near = (1.0 - (i as f32 - pos).abs()).max(0.0);
            let lift = if hover == Some(i) { 0.25 } else { 0.0 };
            let x = thread.star(i).0 - self.t13.width(name) / 2.0;
            self.t13.draw(&mut cv, x, oy + 118.0, name, rgba(p.text, 0.5 + 0.45 * near + 0.25 * lift));
        }

        let (title, blurb) = if self.searching() {
            let n: usize = view(&self.pages, self.page, &self.query).iter().map(|(_, r)| r.len()).sum();
            let found = if n == 0 { "nothing matches that".to_string() } else { format!("{n} result{} across every page", if n == 1 { "" } else { "s" }) };
            ("search", found)
        } else {
            (self.pages[self.page].name, self.pages[self.page].blurb.to_string())
        };
        let end = self.t22.draw(&mut cv, ox + PAD, oy + 152.0, title, rgba(p.text, 1.0));
        // the blurb sits beside the title; a long one takes two lines there
        let lines = kit::wrap(&mut self.t13, &blurb, ox + self.w - PAD - end - 18.0);
        let top = oy + 152.0 - 8.0 * (lines.len() - 1) as f32;
        for (i, line) in lines.iter().enumerate() {
            self.t13.draw(&mut cv, end + 18.0, top + 16.0 * i as f32, line, rgba(p.text, 0.55));
        }
        kit::search_pill(&mut cv, &mut self.t15, ox + self.w - PAD - PILL_W, oy + 23.0, &self.query, "find a setting..");

        let (cw, bh) = (self.cw() as usize, self.body_h() as usize);
        if self.body_stale || self.base.as_ref().is_none_or(|b| b.w != cw || b.h != bh) {
            self.base = Some(self.draw_base());
            self.body_stale = false;
            self.ctl_stale = true;
        }
        if self.ctl_stale || self.body.is_none() {
            let mut body = self.base.clone().expect("made above");
            self.draw_ctls(&mut body);
            self.body = Some(body);
            self.ctl_stale = false;
        }
        cv.over(self.body.as_ref().expect("made above"), (ox + PAD) as i32, (oy + TOP) as i32);

        let total = self.lay().total;
        let more = self.scroll + 1.0 < total - bh as f32;
        if total > bh as f32 {
            let (track, frac) = (bh as f32, bh as f32 / total);
            cv.round_rect(ox + self.w - 14.0, oy + TOP, 4.0, track, 2.0, rgba(p.text, 0.1));
            cv.round_rect(ox + self.w - 14.0, oy + TOP + track * self.scroll / total, 4.0, track * frac, 2.0, rgba(p.star, 0.9));
        }
        let base = oy + self.h - 22.0;
        self.t13.draw(&mut cv, ox + PAD, base, &self.msg, rgba(p.text, 0.55));
        let esc = "esc to close";
        let ew = self.t13.width(esc);
        self.t13.draw(&mut cv, ox + self.w - PAD - ew, base, esc, rgba(p.text, 0.35));
        if more {
            let more_txt = "scroll for more";
            let mw = self.t13.width(more_txt);
            self.t13.draw(&mut cv, ox + self.w - PAD - ew - 24.0 - mw, base, more_txt, rgba(p.star, 0.8));
        }
        cv
    }

    /// The page's cards and the words of their rows, at the body's own origin. The controls come on top (`draw_ctls`).
    fn draw_base(&mut self) -> Canvas {
        let p = palette();
        let (cw, bh) = (self.cw() as usize, self.body_h() as usize);
        let mut cv = Canvas { w: cw, h: bh, px: vec![0; cw * bh] };
        let lay = self.lay();
        for (title, (x, y, w, h)) in &lay.cards {
            if y + h >= 0.0 && *y <= bh as f32 {
                kit::card(&mut cv, &mut self.t13, *x, *y, *w, *h, title);
            }
        }
        for r in &lay.rows {
            let (x, y, w, h) = r.row;
            if y + h < 0.0 || y > bh as f32 {
                continue;
            }
            if !r.first {
                cv.round_rect(x + 1.0, y, w - 2.0, 1.0, 0.0, rgba(p.text, 0.06));
            }
            let words_only = matches!(r.ctl, Ctl::None);
            self.t15.draw(&mut cv, x + INNER, y + 25.0, r.label, if words_only { rgba(p.star, 0.9) } else { rgba(p.text, 0.95) });
            for (i, line) in r.lines.iter().enumerate() {
                self.t13.draw(&mut cv, x + INNER, y + r.hint_y + 16.0 * i as f32, line, rgba(p.text, if words_only { 0.72 } else { 0.5 }));
            }
            if let (true, Some((tw, th, px))) = (r.thumb, &self.thumb) {
                let (tx, ty) = ((x + INNER) as i32, (y + 56.0 + 16.0 * (r.lines.len() - 1) as f32) as i32);
                cv.round_rect(tx as f32 - 1.0, ty as f32 - 1.0, *tw as f32 + 2.0, *th as f32 + 2.0, 3.0, rgba(p.star, 0.3));
                for yy in 0..*th {
                    let py = ty + yy as i32;
                    if py >= 0 && (py as usize) < cv.h && tx >= 0 && tx as usize + tw <= cv.w {
                        cv.px[py as usize * cv.w + tx as usize..py as usize * cv.w + tx as usize + tw].copy_from_slice(&px[yy * tw..(yy + 1) * tw]);
                    }
                }
            }
        }
        cv
    }

    fn draw_ctls(&mut self, cv: &mut Canvas) {
        let bh = cv.h as f32;
        for r in &self.lay().rows {
            let (_, y, _, h) = r.row;
            if y + h >= 0.0 && y <= bh {
                self.draw_ctl(cv, r);
            }
        }
    }

    fn draw_ctl(&mut self, cv: &mut Canvas, r: &Placed) {
        if matches!(r.ctl, Ctl::None) {
            return;
        }
        let p = palette();
        let (cx, cy, cw, ch) = r.ctl_box;
        let val = self.values[r.id].clone();
        match r.ctl {
            Ctl::Slider(min, max, _) => {
                let at = if r.id == "night/temp" { warmth(&val) } else { val.parse().unwrap_or(min) };
                let t = ((at - min) / (max - min)).clamp(0.0, 1.0);
                let my = cy + ch / 2.0;
                self.t13.draw(cv, r.row.0 + INNER, my + 5.0, &shown(r.id, &val), rgba(p.text, 0.7));
                cv.round_rect(cx, my - 2.0, cw, 4.0, 2.0, rgba(p.text, 0.12));
                cv.round_rect(cx, my - 2.0, (cw * t).max(4.0), 4.0, 2.0, rgba(p.star, 0.9));
                let kx = cx + cw * t;
                cv.round_rect(kx - 10.0, my - 10.0, 20.0, 20.0, 10.0, rgba(p.star, 0.25));
                cv.round_rect(kx - 7.5, my - 7.5, 15.0, 15.0, 7.5, rgba(p.text, 0.96));
            }
            Ctl::Choice(opts) => {
                cv.round_rect(cx, cy, cw, ch, ch / 2.0, rgba(p.text, 0.14));
                cv.round_rect(cx + 1.0, cy + 1.0, cw - 2.0, ch - 2.0, ch / 2.0 - 1.0, rgba(p.sky, 1.0));
                let mut sx = cx + 4.0;
                let pad = segment_pad(opts, cw, &mut self.t13);
                for o in opts {
                    let sw = self.t13.width(o) + pad;
                    let on = *o == val;
                    if on {
                        cv.round_rect(sx, cy + 3.0, sw, ch - 6.0, (ch - 6.0) / 2.0, rgba(p.dust, 1.0));
                    }
                    self.t13.draw(cv, sx + pad / 2.0, cy + ch / 2.0 + 5.0, o, rgba(p.text, if on { 1.0 } else { 0.7 }));
                    sx += sw;
                }
            }
            Ctl::Toggle => {
                // k: 0 = off, 1 = on; between them while the knob slides
                let to = if self.is_on(r.id) { 1.0 } else { 0.0 };
                let k = self.knobs.get(r.id).map_or(to, |t| {
                    let e = 1.0 - (1.0 - (t.elapsed().as_secs_f32() / KNOB_SECS).min(1.0)).powi(3); // eases out
                    1.0 - to + (to - (1.0 - to)) * e
                });
                let mix = |a: [f32; 4], b: [f32; 4]| std::array::from_fn::<f32, 4, _>(|i| a[i] + (b[i] - a[i]) * k);
                cv.round_rect(cx, cy, cw, ch, ch / 2.0, mix(rgba(p.text, 0.2), rgba(p.star, 0.75)));
                cv.round_rect(cx + 1.0, cy + 1.0, cw - 2.0, ch - 2.0, ch / 2.0 - 1.0, mix(rgba(p.sky, 1.0), rgba(p.dust, 1.0)));
                let (kx, ky) = (cx + ch / 2.0 + (cw - ch) * k, cy + ch / 2.0);
                cv.round_rect(kx - 5.0, ky - 5.0, 10.0, 10.0, 5.0, rgba(p.text, 0.5 * (1.0 - k))); // the off dot becomes the star
                cv.sparkle(kx, ky, 3.0 + 5.0 * k, rgba(p.star, k));
            }
            Ctl::Path => {
                let focused = self.focus == Some(r.id);
                cv.round_rect(cx, cy, cw, ch, ch / 2.0, rgba(if focused { p.star } else { p.text }, if focused { 0.7 } else { 0.15 }));
                cv.round_rect(cx + 1.0, cy + 1.0, cw - 2.0, ch - 2.0, ch / 2.0 - 1.0, rgba(p.sky, 1.0));
                let hint = val.is_empty() && !focused;
                let shown = if hint { (match r.id { "look/wallpaper" => "~/pictures/sky.jpg", "sky/paper_color" => "#1a1a2e", "keyboard/layout" => "us", "motion/curve" => "0.25,0.1,0.25,1", "weather/place" => "Lisbon", "calendar/source" => "https://.../basic.ics", "launcher/terminal" => "kitty", _ => "" }).to_string() } else { val.clone() };
                // keep the tail of a long path in view
                let tail: String = shown.chars().rev().scan(0.0, |acc, c| { *acc += self.t13.glyph(c).0.advance_width; (*acc < cw - 36.0).then_some(c) }).collect::<Vec<_>>().into_iter().rev().collect();
                let end = self.t13.draw(cv, cx + 18.0, cy + ch / 2.0 + 5.0, &tail, rgba(p.text, if hint { 0.3 } else { 1.0 }));
                if focused {
                    cv.round_rect(end + 1.0, cy + 9.0, 1.5, ch - 18.0, 0.0, rgba(p.text, 0.9));
                }
            }
            Ctl::Swatches => {
                for (n, c) in [p.sky, p.dust, p.mist, p.glow, p.star, p.text].into_iter().enumerate() {
                    let x = cx + n as f32 * 30.0;
                    cv.round_rect(x, cy + 1.0, 24.0, 24.0, 12.0, rgba(p.text, 0.25));
                    cv.round_rect(x + 1.0, cy + 2.0, 22.0, 22.0, 11.0, rgba(c, 1.0));
                }
            }
            Ctl::Curve => {
                cv.round_rect(cx, cy, cw, ch, 10.0, rgba(p.text, 0.15));
                cv.round_rect(cx + 1.0, cy + 1.0, cw - 2.0, ch - 2.0, 9.0, rgba(p.sky, 1.0));
                // the box leaves room above and below for an overshoot; 0..1 sits in the middle band
                let (bx, by, bw, bh) = (cx + 14.0, cy + 26.0, cw - 28.0, ch - 52.0);
                cv.polyline(&[(bx, by + bh), (bx + bw, by)], 1.0, rgba(p.text, 0.2));
                let pts: Vec<(f32, f32)> = (0..=48).map(|i| { let t = i as f32 / 48.0; (bx + bw * t, by + bh * (1.0 - self.pan_ease(t))) }).collect();
                cv.polyline(&pts, 2.0, rgba(p.star, 1.0));
            }
            Ctl::None => {}
            Ctl::Button(text) => {
                cv.round_rect(cx, cy, cw, ch, ch / 2.0, rgba(p.star, 0.85));
                cv.round_rect(cx + 1.0, cy + 1.0, cw - 2.0, ch - 2.0, ch / 2.0 - 1.0, rgba(p.panel, 1.0));
                let tw = self.t13.width(text);
                self.t13.draw(cv, cx + cw / 2.0 - tw / 2.0, cy + ch / 2.0 + 5.0, text, rgba(p.star, 1.0));
            }
        }
    }
}

#[cfg(test)]
impl Ui {
    /// The control of row `id` in screen coordinates, with the card fitted to a 1920x1080 screen.
    fn control_at(&mut self, id: &str) -> Rect {
        self.fit(1920.0, 1080.0);
        let (ox, oy) = self.origin(1920.0, 1080.0);
        let at = |ui: &mut Ui| ui.lay().rows.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("{id} is not on this page")).ctl_box;
        let (_, y, _, h) = at(self);
        if y + h > self.body_h() {
            self.scroll_by((y + h - self.body_h()) / UNIT + 1.0); // as a person would, to reach it
        }
        let (x, y, w, h) = at(self);
        (ox + PAD + x, oy + TOP + y, w, h)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ysh_voice_line_is_read_and_replaced_in_place() {
        let t = "alias g='git'\nexport YSH_VOICE=quiet\n# end\n";
        assert_eq!(super::ysh_voice(t), Some("quiet"));
        assert_eq!(super::with_voice(t, "off"), "alias g='git'\nexport YSH_VOICE=off\n# end\n");
        assert_eq!(super::with_voice("alias a=b", "full"), "alias a=b\nexport YSH_VOICE=full\n");
        assert_eq!(super::ysh_voice("alias a=b"), None);
    }

    use super::*;

    fn with_config<R>(f: impl FnOnce() -> R) -> R {
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(()); // tests share one environment variable and one directory
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("seiza-settings-test-{}", std::process::id()));
        // SAFETY: the mutex above keeps the tests from touching the environment at once.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir) };
        let r = f();
        let _ = std::fs::remove_dir_all(dir);
        r
    }

    const SCREEN: (f32, f32) = (1920.0, 1080.0);

    fn go_to(ui: &mut Ui, name: &str) {
        let i = ui.pages.iter().position(|p| p.name == name).unwrap_or_else(|| panic!("no {name} page"));
        ui.go(i);
    }

    #[test]
    fn every_option_has_a_control() {
        let ids: Vec<&str> = pages().iter().flat_map(|p| p.cards.iter().flat_map(|c| &c.rows)).map(|r| r.id).collect();
        let missing: Vec<String> = seiza_common::conf::OPTS
            .iter()
            .map(|o| format!("{}/{}", o.section, o.key))
            .filter(|id| !ids.contains(&id.as_str()) && !ids.contains(&id.replace("window/", "frame/").as_str()))
            .collect();
        assert!(missing.is_empty(), "options with no control in settings: {missing:?}");
    }

    #[test]
    fn idle_timers_read_as_time_and_file_values_survive() {
        assert_eq!(shown("idle/lock", "0"), "never");
        assert_eq!(shown("idle/lock", "900"), "15 min");
        assert_eq!(shown("idle/dim", "90"), "90s");
        assert_eq!(shown("input/repeat_rate", "25"), "25");
        with_config(|| {
            std::fs::create_dir_all(config::path("seiza.kdl").parent().unwrap()).unwrap();
            std::fs::write(config::path("seiza.kdl"), "idle {\n    off 86400\n}\n").unwrap();
            let mut ui = Ui::new();
            assert_eq!(ui.values["idle/off"], "86400", "past the slider's end, and kept");
            for half in ["2", "2:", "", "20:0", "\"quoted", "https://x.test/a.ics?k=1"] {
                ui.set("night/from", half.into());
                assert_eq!(config::get("night", "from").as_deref(), Some(half), "a half-typed value must not break the file");
                assert_eq!(config::get("idle", "off").as_deref(), Some("86400"));
            }
        });
    }

    #[test]
    fn without_a_seiza_kdl_the_compositors_settings_still_reach_it() {
        with_config(|| {
            let mut ui = Ui::new();
            ui.set("idle/lock", "300".into());
            let kdl = std::fs::read_to_string(config::path("seiza.kdl")).expect("the compositor reads these from seiza.kdl only");
            assert!(kdl.contains("lock 300"), "{kdl}");
        });
    }

    #[test]
    fn a_little_warmth_is_not_the_deepest_red_and_the_font_reaches_every_program() {
        with_config(|| {
            let mut ui = Ui::new();
            go_to(&mut ui, "screens");
            let (w, h) = SCREEN;
            let (cx, cy, cw, ch) = ui.control_at("night/temp");
            ui.press(cx + cw * 0.05, cy + ch / 2.0, w, h, false);
            assert_eq!(ui.values["night/temp"], "6275", "5% is barely warm");
            ui.press(cx + cw, cy + ch / 2.0, w, h, false);
            assert_eq!(ui.values["night/temp"], "2000", "100% is the warmest");
            for (kelvin, text) in [("0", "off"), ("6500", "off"), ("4600", "42%"), ("1000", "100%")] {
                assert_eq!(shown("night/temp", kelvin), text);
            }
            ui.press(cx, cy + ch / 2.0, w, h, false);
            assert_eq!(ui.values["night/temp"], "0", "off stays reachable");
            ui.set("look/font", "x".into());
            for p in ["seiza-notify", "seiza-polkit"] {
                assert!(ui.restart.contains(&p), "{p}");
            }
        });
    }

    #[test]
    fn pages_are_grouped_by_subject() {
        let all = pages();
        let names: Vec<&str> = all.iter().map(|p| p.name).collect();
        assert_eq!(names, ["look", "windows", "bar", "widgets", "screens", "input", "apps", "documentation"]);
        let apps: Vec<&str> = all[6].cards.iter().map(|c| c.title).collect();
        assert_eq!(apps, ["yoru", "launcher", "wonder"]);
    }

    #[test]
    fn a_flipped_toggle_owes_frames_until_its_knob_has_arrived() {
        with_config(|| {
            let mut ui = Ui::new();
            go_to(&mut ui, "windows");
            let (w, h) = SCREEN;
            let (cx, cy, cw, ch) = ui.control_at("motion/reduce");
            ui.press(cx + cw / 2.0, cy + ch / 2.0, w, h, false);
            ui.render(w as usize, h as usize, 1.0);
            assert!(ui.pending(), "the knob is still sliding");
            std::thread::sleep(std::time::Duration::from_secs_f32(KNOB_SECS + 0.05));
            ui.render(w as usize, h as usize, 1.0); // draws the last frame
            ui.render(w as usize, h as usize, 1.0);
            assert!(!ui.pending() && ui.knobs.is_empty());
        });
    }

    #[test]
    fn clicking_controls_saves_to_the_files_the_programs_read() {
        with_config(|| {
            let mut ui = Ui::new();
            go_to(&mut ui, "windows");
            assert_eq!(ui.values["motion/easing"], "drift");
            let (w, h) = SCREEN;
            // the easing choice: click inside its second segment
            let (cx, cy, _, ch) = ui.control_at("motion/easing");
            let second = cx + 4.0 + ui.t13.width("drift") + 30.0 + 15.0;
            assert!(matches!(ui.press(second, cy + ch / 2.0, w, h, false), Effect::ReloadConfig));
            assert_eq!(config::get("motion", "easing").as_deref(), Some("glide"));
            // the reduce toggle
            let (cx, cy, cw, ch) = ui.control_at("motion/reduce");
            ui.press(cx + cw / 2.0, cy + ch / 2.0, w, h, false);
            assert_eq!(config::get("motion", "reduce").as_deref(), Some("1"));
            // a slider: click its far end
            let (cx, cy, cw, ch) = ui.control_at("motion/pan_secs");
            ui.press(cx + cw, cy + ch / 2.0, w, h, false);
            ui.release();
            assert_eq!(config::get("motion", "pan_secs").as_deref(), Some("2.00"));
            // the widgets toggles rewrite the whole file, and ask for a restart
            go_to(&mut ui, "widgets");
            let (cx, cy, cw, ch) = ui.control_at("widgets/calendar"); // calendar off
            ui.press(cx + cw / 2.0, cy + ch / 2.0, w, h, false);
            assert_eq!(std::fs::read_to_string(config::path("widgets")).unwrap(), "clock\nsystem\nmedia\n");
            assert_eq!(ui.restart, ["seiza-widgets"]);
            // a fresh run reads it all back
            assert_eq!(Ui::new().values["widgets/calendar"], "0");
            assert_eq!(Ui::new().values["motion/easing"], "glide");
        });
    }

    #[test]
    fn frame_numbers_are_whole_toggles_read_on_off_and_keys_buttons_write_nothing() {
        with_config(|| {
            std::fs::create_dir_all(config::path("bar").parent().unwrap()).unwrap();
            std::fs::write(config::path("bar"), "date=off\n").unwrap();
            let mut ui = Ui::new();
            assert_eq!(ui.values["bar/date"], "0", "off in the file shows as off");
            assert!(matches!(ui.set("frame/radius", "20".into()), Effect::ReloadConfig));
            assert_eq!(config::get("frame", "radius").as_deref(), Some("20"));
            go_to(&mut ui, "windows");
            let (w, h) = SCREEN;
            let (cx, cy, cw, ch) = ui.control_at("frame/radius");
            ui.press(cx + cw, cy + ch / 2.0, w, h, false);
            assert_eq!(config::get("frame", "radius").as_deref(), Some("32"), "no .00 for the C parser");
            assert!(matches!(ui.set("keys/help", "1".into()), Effect::Run("seiza help")));
            assert!(!config::path("keys").exists());
        });
    }

    #[test]
    fn dragging_a_slider_follows_the_pointer_even_outside_it() {
        with_config(|| {
            let mut ui = Ui::new();
            go_to(&mut ui, "windows");
            let (w, h) = SCREEN;
            let (cx, cy, cw, ch) = ui.control_at("frame/radius");
            ui.press(cx, cy + ch / 2.0, w, h, false);
            assert_eq!(config::get("frame", "radius").as_deref(), Some("0"));
            ui.press(cx + cw / 2.0, cy + 400.0, w, h, true); // far below the slider
            assert_eq!(config::get("frame", "radius").as_deref(), Some("16"));
            ui.release();
            assert!(ui.focus.is_none());
        });
    }

    #[test]
    fn random_picks_a_picture_next_to_the_current_one() {
        let dir = std::env::temp_dir().join(format!("seiza-pics-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(random_picture(dir.to_str().unwrap(), 0).is_none(), "an empty folder has none");
        for n in ["a.jpg", "b.PNG", "notes.txt"] {
            std::fs::write(dir.join(n), "").unwrap();
        }
        let from = dir.join("a.jpg");
        assert!(random_picture(from.to_str().unwrap(), 1).unwrap().ends_with("b.PNG"));
        assert!(random_picture(dir.to_str().unwrap(), 2).unwrap().ends_with("a.jpg"), "the seed wraps");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn layouts_are_checked_against_the_xkb_list() {
        let lst = "! model\n  pc105  PC\n\n! layout\n  pt              Portuguese\n  us              English (US)\n  de              German\n\n! variant\n";
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(check_layouts(&v(&["pt", "us"]), lst).is_ok());
        assert!(check_layouts(&v(&["pt", "uss"]), lst).unwrap_err().contains("closest is us"));
        assert!(check_layouts(&v(&["german"]), lst).unwrap_err().contains("closest is de"));
        assert!(check_layouts(&[], lst).is_err());
    }

    #[test]
    fn typing_goes_to_the_focused_field_else_to_the_search() {
        with_config(|| {
            let mut ui = Ui::new();
            ui.type_text("x");
            assert_eq!(ui.values["look/wallpaper"], "", "no field focused: it is a search");
            assert!(ui.searching());
            assert!(ui.escape() && !ui.searching());
            ui.focus = Some("look/wallpaper");
            ui.type_text("/a");
            ui.type_text("b");
            ui.backspace();
            assert_eq!(ui.values["look/wallpaper"], "/a");
            assert!(ui.escape() && ui.focus.is_none(), "Esc leaves the field first");
            assert!(!ui.escape(), "and then there is nothing left: the caller closes");
        });
    }

    #[test]
    fn typing_finds_settings_on_every_page_and_they_still_work() {
        with_config(|| {
            let mut ui = Ui::new();
            ui.type_text("glow");
            let found = view(&ui.pages, ui.page, &ui.query);
            assert!(found.iter().any(|(t, rows)| t == "windows \u{b7} frame" && rows.iter().any(|r| r.id == "frame/glow")));
            let (w, h) = SCREEN;
            let (cx, cy, _, ch) = ui.control_at("frame/glow");
            ui.press(cx + 20.0, cy + ch / 2.0, w, h, false);
            assert_eq!(config::get("frame", "glow").as_deref(), Some("off"), "a found control is live");
            ui.type_text(" zzzz");
            assert!(view(&ui.pages, ui.page, &ui.query).is_empty());
        });
    }

    #[test]
    fn the_documentation_page_is_all_words_and_found_by_the_search() {
        with_config(|| {
            let mut ui = Ui::new();
            let docs = ui.pages.iter().position(|p| p.name == "documentation").expect("a documentation page");
            assert_eq!(docs, ui.page_count() - 1, "it is the last page");
            let rows: Vec<&Row> = ui.pages[docs].cards.iter().flat_map(|c| &c.rows).collect();
            assert!(rows.len() > 60 && rows.iter().all(|r| matches!(r.ctl, Ctl::None)), "every row is words only");
            let mut ids: Vec<&str> = rows.iter().map(|r| r.id).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), rows.len(), "every row has its own id");
            assert!(ui.values.keys().all(|k| !k.starts_with("doc/")), "no value is read or saved for them");
            for t in ["commands", "guide", "recipes", "options", "files"] {
                assert!(ui.pages[docs].cards.iter().any(|c| c.title.starts_with(t)), "{t}");
            }
            // searching "tile" finds a setting and the documentation about tiling
            ui.type_text("tile");
            let found = view(&ui.pages, ui.page, &ui.query);
            assert!(found.iter().any(|(_, r)| r.iter().any(|r| matches!(r.ctl, Ctl::None))), "docs rows are found");
            // and clicking on words does nothing, anywhere on the page
            ui.escape();
            ui.go(docs);
            let (w, h) = SCREEN;
            for (x, y) in [(300.0, 300.0), (700.0, 400.0), (1200.0, 500.0), (900.0, 700.0)] {
                assert!(matches!(ui.press(x, y, w, h, false), Effect::None));
            }
            assert!(!config::path("look").exists(), "nothing was written");
        });
    }

    #[test]
    fn a_narrow_card_keeps_its_choices_inside_and_night_light_reads_off_without_warmth() {
        with_config(|| {
            let mut ui = Ui::new();
            assert!(!ui.is_on("night/enabled"), "no warmth yet");
            ui.set("night/enabled", "1".into());
            assert!(ui.is_on("night/enabled"));
            go_to(&mut ui, "bar");
            ui.fit(1280.0, 720.0);
            let lay = ui.lay();
            let p = lay.rows.iter().find(|p| p.id == "panel/corner").unwrap();
            assert!(p.ctl_box.0 + p.ctl_box.2 <= p.row.0 + p.row.2 - INNER + 0.01);
        });
    }

    #[test]
    fn controls_sit_beside_their_words_except_sliders_and_wide_choices() {
        with_config(|| {
            let mut ui = Ui::new();
            ui.fit(1920.0, 1080.0);
            let lay = ui.lay();
            let row = |id: &str| lay.rows.iter().find(|p| p.id == id).unwrap();
            let toggle = row("sky/shooting");
            let (x, _, w, _) = toggle.row;
            assert!((toggle.ctl_box.0 + toggle.ctl_box.2 - (x + w - INNER)).abs() < 0.01, "a toggle is at the card's right edge");
            let slider = row("sky/nebula");
            assert!(slider.ctl_box.1 > slider.row.1 + 50.0, "a slider is under its words");
            assert!(row("look/style").ctl_box.1 > row("look/style").row.1 + 50.0, "four segments do not fit beside the words");
            assert!(lay.cards.len() == 4 && lay.total > 0.0);
        });
    }
}
