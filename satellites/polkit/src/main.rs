//! seiza-polkit: the polkit authentication agent. It asks for your password when a program needs admin
//! rights (pkexec, disk mounting, settings tools) and starts with the session.
//!
//! `seiza-polkit`                                   run the agent
//! `seiza-polkit prompt <message> <user> [wrong]`   the password window; prints the password (exit 0) or exits 1
//! `seiza-polkit --dump out.ppm [message [typed [wrong]]]`   draws the window to a file
mod agent;
mod prompt;
mod ui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("prompt") => {
            let (message, user) = (args.get(1).map_or("", String::as_str), args.get(2).map_or("", String::as_str));
            match prompt::run(message, user, args.get(3).is_some_and(|w| w == "wrong")) {
                Some(password) => println!("{password}"),
                None => std::process::exit(1),
            }
        }
        Some("--dump") => {
            let mut ui = ui::Ui::new(args.get(2).map_or("Authentication is needed to run /usr/bin/true as the super user", String::as_str), "yoru", args.get(4).is_some_and(|w| w == "wrong"));
            ui.typed = args.get(3).and_then(|t| t.parse().ok()).unwrap_or(0);
            let cv = ui.render(1920, 1080, 1.0, 0);
            let mut ppm = format!("P6 {} {} 255\n", cv.w, cv.h).into_bytes();
            ppm.extend(cv.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(args.get(1).expect("--dump needs a file"), ppm).unwrap();
        }
        _ => {
            if let Err(e) = agent::run() {
                eprintln!("seiza-polkit: {e}");
                std::process::exit(1);
            }
        }
    }
}
