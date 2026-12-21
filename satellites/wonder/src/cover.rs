//! A track's cover: its YouTube thumbnail, kept in the cache and cut to the card's rounded frame.
use crate::search::Track;
use seiza_common::draw::Canvas;
use std::process::Command;

pub const W: usize = 360;
pub const H: usize = 203;
const R: f32 = 14.0;

/// Blocks on the network the first time: call it from a thread.
pub fn fetch(t: &Track) -> Option<Canvas> {
    sized(t, W, H, R)
}

/// The same picture at another size with corners of radius `r`: the thumbnails in the lists.
pub fn sized(t: &Track, w: usize, h: usize, r: f32) -> Option<Canvas> {
    if t.id.is_empty() || !t.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None; // the id becomes a file name
    }
    let cache = crate::cache::root()?;
    std::fs::create_dir_all(&cache).ok()?;
    let file = cache.join(format!("{}.jpg", t.id));
    if !file.exists() {
        let ok = Command::new("curl").args(["-s", "-m", "15", "-f", "-A", "seiza-wonder", "-o"]).arg(&file).arg(t.thumbnail()).status().ok()?.success();
        if !ok {
            let _ = std::fs::remove_file(&file);
            return None;
        }
    }
    let sz = format!("{w}x{h}");
    let out = Command::new("magick").arg(format!("{}[0]", file.display())).args(["-resize", &format!("{sz}^"), "-gravity", "center", "-extent", &sz, "ppm:-"]).output().ok()?;
    let nl = out.stdout.iter().enumerate().filter(|(_, b)| **b == b'\n').nth(2)?.0 + 1;
    let rgb = out.stdout.get(nl..nl + w * h * 3)?;
    let px = rgb.chunks(3).enumerate().map(|(i, c)| {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let (dx, dy) = ((r - x).max(x - (w as f32 - r)).max(0.0), (r - y).max(y - (h as f32 - r)).max(0.0));
        if dx * dx + dy * dy > r * r { 0 } else { 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32 }
    });
    Some(Canvas { w, h, px: px.collect() })
}
