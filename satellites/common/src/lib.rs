//! What every Seiza satellite needs: the compositor's state stream and a way
//! to send it commands. Both talk to `$XDG_RUNTIME_DIR/seiza.sock`.
pub mod apps;
pub mod art;
pub mod conf;
pub mod config;
pub mod constellation;
pub mod docs;
pub mod draw;
pub mod figure;
pub mod kit;
pub mod notes;
pub mod nowline;
pub mod palette;
pub mod sys;
pub mod voyager;

use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    thread,
    time::Duration,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Star {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub windows: u64,
    pub rgb: [f32; 3], // the colour its overview marker is drawn in
}

/// One state line from `seiza subscribe`. On screen, a world point is at
/// `world * zoom - cam`.
#[derive(Clone, Debug)]
pub struct State {
    pub constellation: String,
    pub layout: String, // the active keyboard layout ("pt"); empty when there is only one
    pub current: String,
    pub overview: bool,
    pub zoom: f64,
    pub cam: (f64, f64),
    pub screen: (f64, f64),
    pub stars: Vec<Star>,
    pub links: Vec<(usize, usize)>, // threads joining stars, as indexes into `stars`
    pub outputs: Vec<OutputState>,  // every monitor's own view; empty from an older Seiza. The fields above are the primary monitor's
}

/// One monitor's own view of the sky: its camera, and whether it shows the constellation.
#[derive(Clone, Debug)]
pub struct OutputState {
    pub name: String,
    pub current: String,
    pub overview: bool,
    pub zoom: f64,
    pub cam: (f64, f64),
    pub screen: (f64, f64),
}

impl State {
    /// The view of the monitor called `output`; the primary monitor's when there is no such one (or none was asked for).
    pub fn view_of(&self, output: Option<&str>) -> OutputState {
        let found = output.and_then(|n| self.outputs.iter().find(|o| o.name == n));
        found.cloned().unwrap_or_else(|| OutputState {
            name: String::new(),
            current: self.current.clone(),
            overview: self.overview,
            zoom: self.zoom,
            cam: self.cam,
            screen: self.screen,
        })
    }

    pub fn parse(line: &str) -> Option<State> {
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        let num = |a: &serde_json::Value, d: f64| a.as_f64().unwrap_or(d);
        Some(State {
            constellation: v["constellation"].as_str()?.to_string(),
            layout: v["layout"].as_str().unwrap_or("").to_string(),
            current: v["current"].as_str().unwrap_or("").to_string(),
            overview: v["overview"].as_bool().unwrap_or(false),
            zoom: num(&v["zoom"], 1.0),
            cam: (num(&v["cam"][0], 0.0), num(&v["cam"][1], 0.0)),
            screen: (num(&v["screen"][0], 1920.0), num(&v["screen"][1], 1080.0)),
            stars: v["stars"]
                .as_array()?
                .iter()
                .map(|s| Star {
                    name: s["name"].as_str().unwrap_or("").to_string(),
                    x: num(&s["x"], 0.0),
                    y: num(&s["y"], 0.0),
                    windows: s["windows"].as_u64().unwrap_or(0),
                    rgb: std::array::from_fn(|i| num(&s["rgb"][i], 1.0) as f32),
                })
                .collect(),
            links: v["links"].as_array().map_or(vec![], |l| l.iter().filter_map(|p| Some((p[0].as_u64()? as usize, p[1].as_u64()? as usize))).collect()),
            outputs: v["outputs"]
                .as_array()
                .map_or(vec![], |l| l.iter().map(|o| OutputState {
                    name: o["name"].as_str().unwrap_or("").to_string(),
                    current: o["current"].as_str().unwrap_or("").to_string(),
                    overview: o["overview"].as_bool().unwrap_or(false),
                    zoom: num(&o["zoom"], 1.0),
                    cam: (num(&o["cam"][0], 0.0), num(&o["cam"][1], 0.0)),
                    screen: (num(&o["screen"][0], 1920.0), num(&o["screen"][1], 1080.0)),
                }).collect()),
        })
    }
}

/// Gold, ice and cream star colors for the sky's own decoration and the session menu. The overview markers'
/// colors come from the compositor, in `Star::rgb`.
pub const STAR_COLORS: [[f32; 3]; 6] = [
    [0.914, 0.831, 0.561], // seiza gold
    [0.663, 0.847, 0.961], // seiza ice
    [0.949, 0.910, 0.788], // moon cream
    [0.788, 0.635, 0.294], // yoru trim gold
    [0.914, 0.831, 0.561],
    [0.663, 0.847, 0.961],
];

/// The clock's format: 24 hours unless `clock=12` is in ~/.config/seiza/look. Read once.
pub fn clock_fmt() -> &'static std::ffi::CStr {
    static TWELVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *TWELVE.get_or_init(|| config::get("look", "clock").as_deref() == Some("12")) { c"%I:%M %p" } else { c"%H:%M" }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

/// What the lock screen moon wears.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Outfit {
    Flowers,
    Shades,
    Scarf,
    Witch,
    Santa,
}

/// The season the sky is dressed for and the moon's outfit, from `sky { season; hemisphere }` and today's date.
/// None when seasons are switched off.
pub fn season() -> Option<(Season, Outfit)> {
    let get = |key| config::get("sky", key).unwrap_or_default();
    dress(&get("season"), get("hemisphere") == "south", &local_time(c"%m%d"))
}

fn dress(setting: &str, south: bool, month_day: &str) -> Option<(Season, Outfit)> {
    use Season::*;
    let month: usize = month_day.get(..2)?.parse().ok()?;
    let season = match setting {
        "off" => return None,
        "spring" => Spring,
        "summer" => Summer,
        "autumn" => Autumn,
        "winter" => Winter,
        _ => [Winter, Spring, Summer, Autumn][(month + if south { 6 } else { 0 }) % 12 / 3],
    };
    let holidays = month == 12 || ("0101"..="0106").contains(&month_day);
    let outfit = match season {
        _ if holidays && !matches!(setting, "spring" | "summer" | "autumn" | "winter") => Outfit::Santa, // Christmas is in December on both halves
        Spring => Outfit::Flowers,
        Summer => Outfit::Shades,
        Autumn if ("1018"..="1031").contains(&month_day) => Outfit::Witch,
        Autumn => Outfit::Scarf,
        Winter => Outfit::Santa,
    };
    Some((season, outfit))
}

#[cfg(test)]
mod season_tests {
    use super::{dress, Outfit::*, Season::*};

    #[test]
    fn seasons_follow_the_calendar_and_the_hemisphere() {
        assert_eq!(dress("auto", false, "0321"), Some((Spring, Flowers)));
        assert_eq!(dress("", false, "0701"), Some((Summer, Shades)));
        assert_eq!(dress("auto", false, "1001"), Some((Autumn, Scarf)));
        assert_eq!(dress("auto", false, "1031"), Some((Autumn, Witch)));
        assert_eq!(dress("auto", false, "0106"), Some((Winter, Santa)));
        assert_eq!(dress("auto", true, "0701"), Some((Winter, Santa)));
        assert_eq!(dress("auto", true, "1225"), Some((Summer, Santa)));
        assert_eq!(dress("spring", false, "1225"), Some((Spring, Flowers)));
        assert_eq!(dress("off", false, "1225"), None);
    }
}

/// The moon's age in days (0 = new), from the mean synodic month.
pub fn moon_age(unix_secs: f64) -> f64 {
    const PERIOD: f64 = 29.530588853;
    const NEW_MOON_2000: f64 = 947_182_440.0; // 2000-01-06 18:14 UTC
    ((unix_secs - NEW_MOON_2000) / 86_400.0).rem_euclid(PERIOD)
}

pub fn moon_name(age: f64) -> &'static str {
    match age {
        a if !(1.5..28.0).contains(&a) => "new moon",
        a if a < 6.5 => "waxing crescent",
        a if a < 8.5 => "first quarter",
        a if a < 13.5 => "waxing gibbous",
        a if a < 16.0 => "full moon",
        a if a < 21.0 => "waning gibbous",
        a if a < 23.0 => "last quarter",
        _ => "waning crescent",
    }
}

/// A local-time string, `fmt` being strftime's.
pub fn local_time(fmt: &std::ffi::CStr) -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let mut buf = [0u8; 64];
        let n = libc::strftime(buf.as_mut_ptr() as *mut _, buf.len(), fmt.as_ptr(), &tm);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }
}

/// The state Seiza is in right now: one line from `seiza subscribe`, then let go. None if Seiza
/// is not there or does not answer in a second.
pub fn snapshot() -> Option<State> {
    let mut s = UnixStream::connect(sock_path()).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    s.write_all(b"seiza subscribe\n").ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    State::parse(&line)
}

fn sock_path() -> String {
    format!("{}/seiza.sock", std::env::var("XDG_RUNTIME_DIR").unwrap_or_default())
}

/// Call `on_state` for every state line, reconnecting if the socket goes away.
/// Blocks; returns when `on_state` returns false (run it on its own thread).
pub fn subscribe(mut on_state: impl FnMut(State) -> bool) {
    loop {
        if let Ok(mut s) = UnixStream::connect(sock_path())
            && s.write_all(b"seiza subscribe\n").is_ok() {
                for line in BufReader::new(s).lines().map_while(Result::ok) {
                    if let Some(st) = State::parse(&line)
                        && !on_state(st) {
                            return;
                        }
                }
            }
        thread::sleep(Duration::from_secs(1));
    }
}

/// Send one command (`"seiza goto 2"`, or a shell line) and return the reply.
pub fn command(line: &str) -> std::io::Result<String> {
    let mut s = UnixStream::connect(sock_path())?;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.write_all(format!("{line}\n").as_bytes())?;
    let mut reply = String::new();
    s.read_to_string(&mut reply)?;
    Ok(reply.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_state_line() {
        let st = State::parse(r#"{"constellation":"default","current":"star 0","overview":false,"zoom":1.0000,"cam":[0.0,-3.5],"screen":[1920,1080],"stars":[{"name":"star 0","x":960,"y":540,"w":1920,"h":1080,"windows":2,"rgb":[0.95,0.6,0.9]}]}"#).unwrap();
        assert_eq!(st.constellation, "default");
        assert_eq!(st.cam, (0.0, -3.5));
        assert_eq!(st.stars[0].windows, 2);
        assert_eq!(st.stars[0].rgb, [0.95, 0.6, 0.9]);
        assert!(st.links.is_empty(), "an older stream without links still parses");
        let st = State::parse(r#"{"constellation":"c","stars":[{"name":"a","x":0,"y":0},{"name":"b","x":1,"y":1}],"links":[[0,1],[1,0]]}"#).unwrap();
        assert_eq!(st.links, [(0, 1), (1, 0)]);
        assert!(State::parse("not json").is_none());
    }

    #[test]
    fn each_output_has_its_own_view() {
        let line = r#"{"constellation":"c","current":"a","overview":false,"zoom":1.0,"cam":[10.0,20.0],"screen":[1280,720],"stars":[],"outputs":[
            {"name":"eDP-1","current":"a","overview":false,"zoom":1.0,"cam":[10.0,20.0],"screen":[1280,720]},
            {"name":"DP-2","current":"b","overview":true,"zoom":0.5,"cam":[-300.0,40.0],"screen":[2560,1440]}]}"#;
        let st = State::parse(line).unwrap();
        assert_eq!(st.outputs.len(), 2);
        let ext = st.view_of(Some("DP-2"));
        assert_eq!((ext.cam, ext.zoom, ext.screen, ext.overview, ext.current.as_str()), ((-300.0, 40.0), 0.5, (2560.0, 1440.0), true, "b"));
        assert_eq!(st.view_of(Some("eDP-1")).cam, (10.0, 20.0));
        assert_eq!(st.view_of(Some("HDMI-9")).cam, (10.0, 20.0), "an output we were not told about gets the primary's view");
        assert_eq!(st.view_of(None).cam, (10.0, 20.0));
        let old = State::parse(r#"{"constellation":"c","zoom":2.0,"cam":[1.0,2.0],"stars":[]}"#).unwrap();
        assert!(old.outputs.is_empty(), "an older stream has no outputs");
        assert_eq!((old.view_of(Some("DP-2")).cam, old.view_of(None).zoom), ((1.0, 2.0), 2.0));
    }
}
