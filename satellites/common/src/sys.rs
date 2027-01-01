//! Readings of how the machine is doing, for the bar and the widgets.
use std::{io::{BufRead, BufReader}, os::unix::process::CommandExt, process::{Command, Stdio}, sync::atomic::{AtomicBool, Ordering::Relaxed}, thread, time::Duration};

/// Runs `cmd` for as long as we live and hands on each line it prints; `live` is set while it runs. It is told to
/// stop when we die, even if killed. Missing or dead, it is tried again in 30 s and the caller polls meanwhile.
pub fn follow(mut cmd: Command, live: &'static AtomicBool, mut on_line: impl FnMut(&str) + Send + 'static) {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // SAFETY: prctl is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        })
    };
    thread::spawn(move || loop { // the death signal follows the spawning thread: this one lives as long as the child
        if let Ok(mut child) = cmd.spawn() {
            live.store(true, Relaxed);
            if let Some(out) = child.stdout.take() {
                BufReader::new(out).lines().map_while(Result::ok).for_each(|l| on_line(&l));
            }
            live.store(false, Relaxed);
            let _ = child.kill();
            let _ = child.wait();
        }
        thread::sleep(Duration::from_secs(30));
    });
}

/// (total, idle) CPU time counters; two readings give the load in between.
pub fn read_cpu_counters() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let n: Vec<u64> = stat.lines().next()?.split_whitespace().skip(1).take(8).filter_map(|v| v.parse().ok()).collect();
    (n.len() == 8).then(|| (n.iter().sum(), n[3] + n[4])) // idle + iowait
}

pub fn read_ram_pct() -> Option<u32> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb = |key: &str| info.lines().find(|l| l.starts_with(key))?.split_whitespace().nth(1)?.parse::<f64>().ok();
    Some((100.0 * (1.0 - kb("MemAvailable:")? / kb("MemTotal:")?)).round() as u32)
}

/// CPU temperature in Celsius: the first hwmon chip that looks like a CPU.
pub fn read_temp() -> Option<u32> {
    for e in std::fs::read_dir("/sys/class/hwmon").ok()?.filter_map(Result::ok) {
        let name = std::fs::read_to_string(e.path().join("name")).unwrap_or_default();
        if ["k10temp", "coretemp", "zenpower", "cpu_thermal"].contains(&name.trim())
            && let Ok(t) = std::fs::read_to_string(e.path().join("temp1_input")) {
                return Some(t.trim().parse::<u32>().ok()? / 1000);
            }
    }
    None
}

/// (percent, charging) of the first battery, if the machine has one.
pub fn read_battery() -> Option<(u32, bool)> {
    let dir = std::fs::read_dir("/sys/class/power_supply").ok()?.filter_map(Result::ok).find(|e| e.file_name().to_string_lossy().starts_with("BAT"))?.path();
    let pct = std::fs::read_to_string(dir.join("capacity")).ok()?.trim().parse().ok()?;
    let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default();
    Some((pct, status.trim() == "Charging"))
}

/// Whether the machine is running off its battery (a full one on the charger is not).
pub fn on_battery() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else { return false };
    dir.filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("BAT"))
        .any(|e| std::fs::read_to_string(e.path().join("status")).is_ok_and(|s| s.trim() == "Discharging"))
}

pub fn read_load() -> Option<f32> {
    std::fs::read_to_string("/proc/loadavg").ok()?.split_whitespace().next()?.parse().ok()
}
