use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

const SCRIPT: &str = include_str!("nowplaying.js");

fn osa() -> Command {
    let mut c = Command::new("/usr/bin/osascript");
    c.args(["-l", "JavaScript", "-e", SCRIPT]);
    c
}

pub fn start() {
    std::thread::spawn(|| loop {
        if let Ok(mut child) = osa().stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            if let Some(out) = child.stdout.take() {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Ok(mut v) = serde_json::from_str::<Value>(&line) {
                        // Sniff the image type so the UI can build a data URI.
                        if let Some(a) = v["art"].as_str().filter(|a| !a.is_empty()) {
                            let mime = if a.starts_with("iVBOR") { "png" } else { "jpeg" };
                            v["art"] = json!(format!("data:image/{mime};base64,{a}"));
                        }
                        crate::on_main(move || crate::emit("media", &v));
                    }
                }
            }
            let _ = child.wait();
        }
        std::thread::sleep(Duration::from_secs(2));
    });
}

/// MediaRemote command ids: 2 = play/pause, 4 = next, 5 = previous.
pub fn command(n: i64) {
    crate::sys::run(osa().args(["cmd", &n.to_string()]));
}

pub fn seek(secs: f64) {
    crate::sys::run(osa().args(["seek", &secs.to_string()]));
}
