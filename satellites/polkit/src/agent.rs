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
pub const TRIES: usize = 3;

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

/// Show the prompt window (a child process, which also checks the password) until it is right. Err if it
/// was cancelled or the tries ran out.
fn authenticate(cookie: &str, message: &str, user: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe).args(["prompt", message, user]).stdin(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    writeln!(child.stdin.take().ok_or("no prompt input")?, "{cookie}").map_err(|e| e.to_string())?;
    OPEN.lock().unwrap().push((cookie.to_string(), child.id()));
    let status = child.wait();
    OPEN.lock().unwrap().retain(|(c, _)| c != cookie);
    if status.is_ok_and(|s| s.success()) { Ok(()) } else { Err("not authenticated".into()) }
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

/// One go at it with polkit's helper: it asks for the password through PAM, we answer with `password`.
/// shortcut: every PAM prompt gets the same password; upgrade if a PAM stack ever asks for something else.
pub fn check(cookie: &str, user: &str, password: &str) -> Result<bool, String> {
    let Helper { mut input, output, mut child } = start_helper(cookie, user)?;
    let mut granted = false;
    for line in BufReader::new(output).lines().map_while(Result::ok) {
        if line.starts_with("PAM_PROMPT_ECHO_OFF") || line.starts_with("PAM_PROMPT_ECHO_ON") {
            writeln!(input, "{password}").map_err(|e| e.to_string())?;
        } else if line.starts_with("SUCCESS") {
            granted = true;
            break;
        } else if line.starts_with("FAILURE") {
            break;
        }
    }
    drop(input);
    if let Some(c) = child.as_mut() {
        let _ = c.wait();
    }
    Ok(granted)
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
    // a restarted session must not leave this agent holding the registration: leave when the compositor's socket is gone
    let socket = std::env::var("WAYLAND_DISPLAY").ok().map(|d| match std::env::var("XDG_RUNTIME_DIR") {
        Ok(dir) if !d.starts_with('/') => format!("{dir}/{d}"),
        _ => d,
    });
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3));
        if socket.as_deref().is_some_and(|p| !std::path::Path::new(p).exists()) {
            eprintln!("seiza-polkit: the compositor is gone, leaving");
            return Ok(());
        }
    }
}
