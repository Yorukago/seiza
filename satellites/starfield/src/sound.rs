//! The sky's sounds: rain while it rains, crickets on a clear summer night. Off unless `sky { sounds }` is on.
use std::{os::unix::process::CommandExt, process::{Child, Command, Stdio}, sync::{atomic::{AtomicU8, Ordering}, Arc}, thread, time::{Duration, Instant}};

pub const SILENT: u8 = 0;
const RAIN: u8 = 1;
const CRICKETS: u8 = 2;

/// Which sound the sky calls for.
pub fn pick(wet: bool, clear_summer: bool, hour: f32, saving: bool) -> u8 {
    if saving { SILENT } else if wet { RAIN } else if clear_summer && !(6.0..20.0).contains(&hour) { CRICKETS } else { SILENT }
}

/// Anything with media controls that is playing: the sky keeps quiet then.
fn something_playing() -> bool {
    Command::new("playerctl").args(["-a", "status"]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).lines().any(|l| l == "Playing"))
}

fn play(kind: u8, volume: f32) -> Option<Child> {
    let name = if kind == RAIN { "rain.wav" } else { "crickets.wav" };
    let file = std::env::current_exe().ok()?.parent()?.parent()?.join("share/seiza/sounds").join(name);
    let mut cmd = Command::new("pw-play");
    cmd.arg(format!("--volume={volume}")).arg(file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: prctl is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        })
    };
    cmd.spawn().ok()
}

/// Plays whatever the returned flag asks for, over and over.
/// shortcut: one player per loop, so the clip dips once a minute; mix it ourselves if that grates.
pub fn start() -> Arc<AtomicU8> {
    let want = Arc::new(AtomicU8::new(SILENT));
    let flag = want.clone();
    thread::spawn(move || {
        let (mut child, mut now, mut allowed): (Option<Child>, (u8, f32), (u8, f32)) = (None, (SILENT, 0.0), (SILENT, 0.0));
        let mut looked: Option<Instant> = None;
        loop {
            let kind = flag.load(Ordering::Relaxed);
            if looked.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
                looked = Some(Instant::now());
                let on = kind != SILENT && seiza_common::config::flag("sky", "sounds", false) && !something_playing();
                let volume = seiza_common::config::get("sky", "volume").and_then(|v| v.parse::<f32>().ok()).unwrap_or(40.0);
                allowed = if on { (kind, volume.clamp(0.0, 100.0) / 100.0) } else { (SILENT, 0.0) };
            }
            let running = child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
            if running && now != allowed && let Some(mut c) = child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            if allowed.0 != SILENT && (!running || now != allowed) {
                child = play(allowed.0, allowed.1);
                now = allowed;
                if child.is_none() {
                    thread::sleep(Duration::from_secs(30)); // no pw-play: do not spin
                }
            }
            thread::sleep(Duration::from_millis(200));
        }
    });
    want
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sky_picks_its_sound() {
        assert_eq!(pick(true, false, 12.0, false), RAIN);
        assert_eq!(pick(false, true, 23.0, false), CRICKETS);
        assert_eq!(pick(false, true, 3.0, false), CRICKETS);
        assert_eq!(pick(false, true, 12.0, false), SILENT);
        assert_eq!(pick(false, false, 23.0, false), SILENT);
        assert_eq!(pick(true, false, 12.0, true), SILENT, "quiet on battery");
    }
}
