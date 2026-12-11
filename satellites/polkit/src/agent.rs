//! The polkit authentication agent: registers this login session with polkitd, and when a program needs
//! admin rights, polkitd calls `BeginAuthentication` here. We show the prompt (`seiza-polkit prompt`, a
//! child process), and hand the password to polkit's own setuid helper, which does the real check and
//! tells polkitd. Seiza never verifies a password itself.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::MetadataExt, net::UnixStream},
    process::{Command, Stdio},
    sync::Mutex,
};

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const PATH: &str = "/org/seiza/PolicyKit1/AuthenticationAgent";
const HELPER: &str = "/usr/lib/polkit-1/polkit-agent-helper-1";
const TRIES: usize = 3;

/// The prompt window each request in flight has open, by cookie, so polkitd can cancel it.
static OPEN: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());

struct Agent;

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    async fn begin_authentication(
        &self,
        _action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
    ) -> zbus::fdo::Result<()> {
        let Some(user) = pick_user(&identities) else { return Err(zbus::fdo::Error::Failed("no user to authenticate as".into())) };
        blocking::unblock(move || authenticate(&cookie, &message, &user)).await.map_err(zbus::fdo::Error::Failed)
    }

    async fn cancel_authentication(&self, cookie: String) -> zbus::fdo::Result<()> {
        let open = OPEN.lock().unwrap();
        for (_, pid) in open.iter().filter(|(c, _)| *c == cookie) {
            let _ = Command::new("kill").arg(pid.to_string()).status(); // the prompt exits as if cancelled
        }
        Ok(())
    }
}

/// The login name to check the password of: ourselves if polkit allows that, else the first user it lists.
fn pick_user(identities: &[(String, HashMap<String, OwnedValue>)]) -> Option<String> {
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    let uids: Vec<u32> = identities.iter().filter(|(k, _)| k == "unix-user").filter_map(|(_, d)| d.get("uid")?.downcast_ref::<u32>().ok()).collect();
    let uid = uids.iter().copied().find(|u| Some(*u) == me).or(uids.first().copied())?;
    // shortcut: /etc/passwd only, so a user that only the network knows is not found; upgrade to getpwuid_r when that bites.
    std::fs::read_to_string("/etc/passwd").ok()?.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.get(2).and_then(|u| u.parse::<u32>().ok()) == Some(uid)).then(|| f[0].to_string())
    })
}

/// Ask for the password (a prompt window, in a child process). None if it was cancelled.
fn ask(cookie: &str, message: &str, user: &str, wrong: bool) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let child = Command::new(exe).args(["prompt", message, user, if wrong { "wrong" } else { "" }]).stdout(Stdio::piped()).spawn().ok()?;
    OPEN.lock().unwrap().push((cookie.to_string(), child.id()));
    let out = child.wait_with_output();
    OPEN.lock().unwrap().retain(|(c, _)| c != cookie);
    let out = out.ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
}

enum Outcome {
    Granted,
    Wrong,
    Cancelled,
}

/// Where polkit 126 and later run the helper (socket-activated, no setuid binary).
const HELPER_SOCKET: &str = "/run/polkit/agent-helper.socket";

/// Both ends of a conversation with the helper, and the child to reap when the setuid helper was spawned.
struct Helper {
    input: Box<dyn Write>,
    output: Box<dyn std::io::Read>,
    child: Option<std::process::Child>,
}

fn start_helper(cookie: &str, user: &str) -> Result<Helper, String> {
    if std::path::Path::new(HELPER_SOCKET).exists() {
        let sock = UnixStream::connect(HELPER_SOCKET).map_err(|e| format!("cannot reach {HELPER_SOCKET}: {e}"))?;
        let mut input = sock.try_clone().map_err(|e| e.to_string())?;
        writeln!(input, "{user}\n{cookie}").map_err(|e| e.to_string())?; // the socket helper reads the user first
        return Ok(Helper { input: Box::new(input), output: Box::new(sock), child: None });
    }
    let mut child = Command::new(HELPER).arg(user).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("cannot run {HELPER}: {e}"))?;
    let mut input = child.stdin.take().ok_or("no helper input")?;
    writeln!(input, "{cookie}").map_err(|e| e.to_string())?;
    let output = child.stdout.take().ok_or("no helper output")?;
    Ok(Helper { input: Box::new(input), output: Box::new(output), child: Some(child) })
}

/// One go at it with polkit's helper: it asks for the password through PAM, we ask the person.
fn attempt(cookie: &str, message: &str, user: &str, wrong: bool) -> Result<Outcome, String> {
    let Helper { mut input, output, mut child } = start_helper(cookie, user)?;
    let mut outcome = Outcome::Wrong;
    for line in BufReader::new(output).lines().map_while(Result::ok) {
        if line.starts_with("PAM_PROMPT_ECHO_OFF") || line.starts_with("PAM_PROMPT_ECHO_ON") {
            let Some(pw) = ask(cookie, message, user, wrong) else {
                outcome = Outcome::Cancelled;
                break;
            };
            writeln!(input, "{pw}").map_err(|e| e.to_string())?;
        } else if line.starts_with("SUCCESS") {
            outcome = Outcome::Granted;
            break;
        } else if line.starts_with("FAILURE") {
            break;
        }
    }
    drop(input);
    if let Some(c) = child.as_mut() {
        if matches!(outcome, Outcome::Cancelled) {
            let _ = c.kill();
        }
        let _ = c.wait();
    }
    Ok(outcome)
}

fn authenticate(cookie: &str, message: &str, user: &str) -> Result<(), String> {
    for go in 0..TRIES {
        match attempt(cookie, message, user, go > 0)? {
            Outcome::Granted => return Ok(()),
            Outcome::Cancelled => return Err("cancelled".into()),
            Outcome::Wrong => {}
        }
    }
    Err("too many wrong passwords".into())
}

/// The id of the login session this process runs in, which is what we register for.
fn session_id(conn: &zbus::blocking::Connection) -> zbus::Result<String> {
    if let Ok(id) = std::env::var("XDG_SESSION_ID") {
        return Ok(id);
    }
    let manager = zbus::blocking::Proxy::new(conn, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?;
    let session: OwnedObjectPath = manager.call("GetSessionByPID", &(std::process::id(),))?;
    zbus::blocking::Proxy::new(conn, "org.freedesktop.login1", session, "org.freedesktop.login1.Session")?.get_property("Id")
}

pub fn run() -> zbus::Result<()> {
    let conn = zbus::blocking::connection::Builder::system()?.serve_at(PATH, Agent)?.build()?;
    let session = session_id(&conn)?;
    let authority = zbus::blocking::Proxy::new(&conn, "org.freedesktop.PolicyKit1", "/org/freedesktop/PolicyKit1/Authority", "org.freedesktop.PolicyKit1.Authority")?;
    let subject = ("unix-session", HashMap::from([("session-id", Value::from(session.clone()))]));
    let locale = std::env::var("LANG").unwrap_or_else(|_| "en_US.UTF-8".into());
    authority.call_method("RegisterAuthenticationAgent", &(subject, locale, PATH))?;
    eprintln!("seiza-polkit: the authentication agent for session {session}");
    loop {
        std::thread::park();
    }
}
