//! seiza-sleep: locks the screen before the machine suspends, however it was asked to (lid, power
//! button, `systemctl suspend`, idle). It holds a logind "delay" inhibitor, so the system waits for
//! the lock to be up before it goes to sleep.

use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::mpsc::channel,
    thread,
    time::Duration,
};
use zbus::{blocking::{Connection, Proxy}, zvariant::OwnedFd};

fn inhibit(logind: &Proxy) -> Option<OwnedFd> {
    logind.call("Inhibit", &("sleep", "seiza", "lock the screen before sleeping", "delay")).ok()
}

/// Start the locker and wait until it says the session is locked, gives up, or `limit` passes.
fn lock(mut cmd: Command, limit: Duration) {
    let mut child = match cmd.stdout(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(e) => return eprintln!("seiza-sleep: cannot run seiza-lock: {e}"),
    };
    let out = child.stdout.take().expect("stdout is piped");
    let (tx, rx) = channel();
    thread::spawn(move || {
        let _ = BufReader::new(out).read_line(&mut String::new()); // a line, or the end if the locker quit
        let _ = tx.send(());
        let _ = child.wait();
    });
    let _ = rx.recv_timeout(limit);
}

fn main() -> zbus::Result<()> {
    // One per user: it outlives a restarted session, and every copy would run the lock.
    let _only = zbus::blocking::Connection::session().and_then(|c| c.request_name_with_flags("org.seiza.Sleep", zbus::fdo::RequestNameFlags::DoNotQueue.into()).map(|_| c)); // a taken name is an error, not a place in a queue
    if let Err(e) = &_only {
        return {
            eprintln!("seiza-sleep: already running ({e})");
            Ok(())
        };
    }
    let conn = Connection::system()?;
    let logind = Proxy::new(&conn, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?;
    let mut hold = inhibit(&logind);
    for signal in logind.receive_signal("PrepareForSleep")? {
        if signal.body().deserialize::<bool>()? {
            lock(Command::new("seiza-lock"), Duration::from_secs(3)); // logind waits 5 s at most by default
            hold = None; // let the system go to sleep
        } else {
            hold = inhibit(&logind); // awake again: take the delay lock for the next sleep
        }
    }
    drop(hold);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn waited(script: &str, limit_ms: u64) -> Duration {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        let start = Instant::now();
        lock(cmd, Duration::from_millis(limit_ms));
        start.elapsed()
    }

    #[test]
    fn waits_for_the_lock_but_never_past_the_limit() {
        assert!(waited("echo locked; exec sleep 2", 5000) < Duration::from_secs(1), "locked: go on");
        assert!(waited("exit 1", 5000) < Duration::from_secs(1), "the locker quit: go on");
        assert!(waited("exec sleep 2", 200) < Duration::from_secs(1), "no answer: give up");
        assert!(waited("sleep 0.3; echo locked", 5000) >= Duration::from_millis(300), "slow lock: wait for it");
    }
}
