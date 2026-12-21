//! The lyric lines being sung (before, now, after): seiza-wonder publishes them, the lock screen shows them.
//! One file in the private runtime directory: wonder's pid, then the three lines.

use std::path::PathBuf;

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("seiza-lyrics"))
}

/// None takes them down: paused, stopped, or nothing to follow.
pub fn publish(lines: Option<&[String; 3]>) {
    let Some(p) = path() else { return };
    let _ = match lines {
        Some(l) => {
            let tmp = p.with_extension("tmp"); // renamed into place, so a reader never sees half a file
            std::fs::write(&tmp, format!("{}\n{}\n", std::process::id(), l.join("\n"))).and_then(|_| std::fs::rename(tmp, p))
        }
        None => std::fs::remove_file(p),
    };
}

pub fn read() -> Option<[String; 3]> {
    parse(&std::fs::read_to_string(path()?).ok()?)
}

/// The pid is checked so a killed wonder does not leave its last line on the screen.
fn parse(text: &str) -> Option<[String; 3]> {
    let mut l = text.lines();
    let pid: u32 = l.next()?.parse().ok()?;
    if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
        return None;
    }
    Some([l.next()?.into(), l.next()?.into(), l.next()?.into()])
}

#[cfg(test)]
mod tests {
    #[test]
    fn lines_count_only_while_their_writer_lives() {
        let alive = format!("{}\na\n\nc\n", std::process::id());
        assert_eq!(super::parse(&alive), Some(["a".into(), "".into(), "c".into()]));
        assert_eq!(super::parse("4294967295\na\nb\nc\n"), None);
        assert_eq!(super::parse("junk"), None);
    }
}
