//! Seiza's small config files: `~/.config/seiza/<file>`, lines of `key=value`,
//! `#` comments. The settings page writes them; each program reads its own.

use std::path::PathBuf;

pub fn path(file: &str) -> PathBuf {
    let dir = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
    PathBuf::from(dir).join("seiza").join(file)
}

fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim())
}

/// A yes/no setting: 1, on, true or yes; or 0, off, false or no. `default` if it is not there or says something else.
pub fn flag(file: &str, key: &str, default: bool) -> bool {
    match get(file, key).as_deref() {
        Some("1" | "on" | "true" | "yes") => true,
        Some("0" | "off" | "false" | "no") => false,
        _ => default,
    }
}

/// seiza.kdl first, then the old per-topic file.
pub fn get(file: &str, key: &str) -> Option<String> {
    crate::conf::load().and_then(|c| c.values.get(&format!("{file}/{key}")).cloned()).or_else(|| value(&std::fs::read_to_string(path(file)).ok()?, key).map(String::from))
}

/// A city as it goes into a web address: spaces as `+`, anything unusual as its UTF-8 bytes (Évora, São Paulo).
pub fn url_place(place: &str) -> String {
    place.trim().bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_,.".contains(&b) { (b as char).to_string() } else if b == b' ' { "+".into() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod edit_tests {
    #[test]
    fn a_file_that_cannot_be_read_is_not_taken_for_an_empty_one() {
        let p = std::env::temp_dir().join(format!("seiza-edit-{}", std::process::id()));
        assert_eq!(super::read_to_edit(&p).unwrap(), "");
        std::fs::write(&p, b"# caf\xe9\n").unwrap();
        assert!(super::read_to_edit(&p).is_err());
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod url_tests {
    #[test]
    fn a_city_with_accents_is_encoded_as_utf8() {
        assert_eq!(super::url_place(" São Paulo "), "S%C3%A3o+Paulo");
        assert_eq!(super::url_place("Évora"), "%C3%89vora");
        assert_eq!(super::url_place("a?b&c"), "a%3Fb%26c");
    }
}

/// `text` with `key` set to `val`: replaces the line if there is one, else adds it. Other lines stay as they are.
fn with_value(text: &str, key: &str, val: &str) -> String {
    let mut done = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| match l.split_once('=') {
            Some((k, _)) if !l.trim_start().starts_with('#') && k.trim() == key => {
                done = true;
                format!("{key}={val}")
            }
            _ => l.to_string(),
        })
        .collect();
    if !done {
        out.push(format!("{key}={val}"));
    }
    out.join("\n") + "\n"
}

/// The text of a file that is about to be rewritten: empty when there is none yet, an error when it is there but
/// cannot be read (not UTF-8, say), so it is not replaced by the little that was going to be added.
pub fn read_to_edit(path: &std::path::Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

pub fn set(file: &str, key: &str, val: &str) -> std::io::Result<()> {
    if crate::conf::set(file, key, val)? {
        return Ok(());
    }
    let p = path(file);
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(&p, with_value(&read_to_edit(&p)?, key, val))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_read_yes_and_no_and_fall_back() {
        let dir = std::env::temp_dir().join(format!("seiza-flag-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("seiza")).unwrap();
        std::fs::write(dir.join("seiza/f"), "a=on\nb=0\nc=maybe\n").unwrap();
        // SAFETY: this is the only test in the crate that sets the config directory.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir) };
        assert!(flag("f", "a", false) && !flag("f", "b", true));
        assert!(flag("f", "c", true) && !flag("f", "c", false), "something else means the default");
        assert!(flag("f", "missing", true) && !flag("nofile", "a", false));
        crate::conf::tests::set_edits_in_place_and_keeps_comments(&dir);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_and_rewrites_one_key_and_keeps_the_rest() {
        let t = "# sky\nnebula = 0.4\nother=1\n#nebula=9\n";
        assert_eq!(value(t, "nebula"), Some("0.4"));
        assert_eq!(value(t, "missing"), None);
        assert_eq!(with_value(t, "nebula", "0.7"), "# sky\nnebula=0.7\nother=1\n#nebula=9\n");
        assert_eq!(with_value("", "a", "b"), "a=b\n");
        assert_eq!(with_value("x=1", "a", "b"), "x=1\na=b\n");
    }
}
