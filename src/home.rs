//! Home Assistant, for the plugin of that name. The address and token stay here: the page can ask for
//! rooms and readings and for the few actions below, and never sees the token or picks an address.

use serde_json::{json, Map, Value};
use std::io::Write;
use std::process::{Command, Stdio};

const ITEM: &str = "Ledge Home Assistant";
/// What can be shown. Locks and sensors have no actions.
const KINDS: [&str; 14] = ["light", "switch", "fan", "cover", "climate", "media_player", "scene", "script", "button", "input_boolean", "input_button", "lock", "sensor", "binary_sensor"];
/// The only details that reach the page.
const TOLD: [&str; 20] = [
    "friendly_name", "brightness", "rgb_color", "color_temp_kelvin", "supported_color_modes", "current_temperature", "temperature", "min_temp", "max_temp", "target_temp_step", "hvac_action", "hvac_modes", "current_position",
    "percentage", "volume_level", "media_title", "media_artist", "unit_of_measurement", "device_class", "assumed_state",
];

#[derive(Clone)]
struct Door {
    url: String,
    token: String,
}

/// "http://10.0.0.5:8123", from what was typed. Without encryption only for addresses inside the home,
/// because the token goes along with every request.
fn address(s: &str) -> Result<String, String> {
    let s = s.trim().trim_end_matches('/');
    let (scheme, rest) = s.split_once("://").unwrap_or(("http", s));
    let scheme = scheme.to_ascii_lowercase();
    let (host, port) = rest.split_once(':').map_or((rest, None), |(h, p)| (h, Some(p)));
    let host = host.to_ascii_lowercase();
    let port_ok = port.is_none_or(|p| p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|p| p > 0));
    let host_ok = (1..100).contains(&host.len()) && !host.starts_with(['-', '.']) && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
    if !["http", "https"].contains(&scheme.as_str()) || !port_ok || !host_ok {
        return Err("Use an address like http://homeassistant.local:8123".into());
    }
    let inside = match host.parse::<std::net::Ipv4Addr>() {
        Ok(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Err(_) => !host.contains('.') || [".local", ".lan", ".home", ".internal", ".home.arpa"].iter().any(|e| host.ends_with(e)),
    };
    if scheme == "http" && !inside {
        return Err("An address outside your home has to start with https://".into());
    }
    Ok(format!("{scheme}://{host}{}", port.map(|p| format!(":{p}")).unwrap_or_default()))
}

fn token_ok(s: &str) -> bool {
    (20..2000).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn id_ok(s: &str) -> bool {
    s.len() < 256 && s.split_once('.').is_some_and(|(kind, name)| KINDS.contains(&kind) && !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
}

/// Runs a tool with its secrets on stdin, where other programs can't see them in the list of processes.
fn tell(cmd: &mut Command, input: &str) -> Option<(i32, Vec<u8>)> {
    let mut c = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let sent = c.stdin.take()?.write_all(input.as_bytes());
    let out = c.wait_with_output().ok()?;
    sent.ok()?;
    Some((out.status.code()?, out.stdout))
}

/// The Keychain, through the system's own tool. Ledge isn't signed by a registered developer, so asking
/// directly would bring up a password prompt after every update.
fn door() -> Option<Door> {
    #[cfg(debug_assertions)]
    if let Some((url, token)) = std::env::var("LEDGE_HOME").ok().as_deref().and_then(|s| s.split_once(' ')) {
        return Some(Door { url: address(url).ok()?, token: token.into() });
    }
    let (code, out) = tell(Command::new("/usr/bin/security").args(["find-generic-password", "-s", ITEM, "-w"]), "")?;
    let s = String::from_utf8(out).ok().filter(|_| code == 0)?;
    let (url, token) = s.trim().split_once(' ')?;
    token_ok(token).then_some(Door { url: address(url).ok()?, token: token.into() })
}

fn keep(d: &Door) -> bool {
    // Both parts were checked, so there is nothing in them that could end the quotes.
    let line = format!("add-generic-password -U -a ledge -s \"{ITEM}\" -w \"{} {}\"\n", d.url, d.token);
    tell(Command::new("/usr/bin/security").arg("-i"), &line).is_some_and(|(c, _)| c == 0) && door().is_some_and(|x| x.token == d.token)
}

/// One run of curl for all paths, over one connection. Answers come back in order as JSON.
fn ask(d: &Door, paths: &[String], body: Option<&Value>) -> Result<Vec<Value>, String> {
    // In curl's own settings format, so quotes and backslashes need escaping.
    let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut conf = format!("header = \"Authorization: Bearer {}\"\nheader = \"Content-Type: application/json\"\n", d.token);
    if let Some(b) = body {
        conf += &format!("data-binary = \"{}\"\n", q(&b.to_string()));
    }
    for p in paths {
        conf += &format!("url = \"{}{}\"\n", d.url, q(p));
    }
    let mut c = Command::new("/usr/bin/curl");
    c.args(["-q", "-g", "-sS", "--no-location", "--noproxy", "*", "--proto", "=http,https", "--connect-timeout", "4", "--max-time", "12", "--max-filesize", "16777216", "-A", "Ledge", "-w", "\n%{stderr}%{http_code}\n", "-K", "-"]);
    let mut run = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    run.stdin.take().ok_or("curl")?.write_all(conf.as_bytes()).map_err(|e| e.to_string())?;
    let out = run.wait_with_output().map_err(|e| e.to_string())?;
    let codes = String::from_utf8_lossy(&out.stderr);
    if codes.lines().any(|l| l == "401") {
        return Err("Home Assistant doesn’t accept the token. Connect again in Settings".into());
    }
    if !out.status.success() {
        return Err("Home Assistant can’t be reached".into());
    }
    if codes.lines().any(|l| l == "403") {
        return Err("Home Assistant refused this Mac".into());
    }
    serde_json::Deserializer::from_slice(&out.stdout).into_iter::<Value>().collect::<Result<_, _>>().map_err(|_| "Home Assistant gave an answer Ledge can’t read".into())
}

/// Checks and keeps a new address and token.
pub fn connect(url: &str, token: &str) -> Result<(), String> {
    let d = Door { url: address(url)?, token: token.trim().into() };
    if !token_ok(&d.token) {
        return Err("That isn’t a long-lived access token".into());
    }
    match ask(&d, &["/api/".into()], None).map_err(|e| e.replace(". Connect again in Settings", ""))?.first() {
        Some(v) if v["message"].as_str().is_some_and(|m| m.contains("API running")) => {}
        _ => return Err("There is no Home Assistant at that address".into()),
    }
    if keep(&d) { Ok(()) } else { Err("The token couldn’t be kept in the Keychain".into()) }
}

pub fn forget() {
    while tell(Command::new("/usr/bin/security").args(["delete-generic-password", "-s", ITEM]), "").is_some_and(|(c, _)| c == 0) {}
}

/// The address, for Settings.
pub fn at() -> Option<String> {
    door().map(|d| d.url)
}

/// Every room with what is in it. Only administrators may ask for rooms, so others get one long list.
fn rooms(d: &Door) -> Result<Value, String> {
    let ask_rooms = format!(
        "{{%- set kinds = {} -%}}{{%- set out = namespace(r=[], seen=[]) -%}}{{%- for a in areas() -%}}{{%- set n = namespace(e=[]) -%}}{{%- for e in area_entities(a) if e.split('.')[0] in kinds and states[e] is not none and not is_hidden_entity(e) -%}}{{%- set n.e = n.e + [[e, states[e].name, states[e].attributes.get('device_class')]] -%}}{{%- set out.seen = out.seen + [e] -%}}{{%- endfor -%}}{{%- if n.e -%}}{{%- set out.r = out.r + [[a, area_name(a), n.e]] -%}}{{%- endif -%}}{{%- endfor -%}}{{%- set n = namespace(e=[]) -%}}{{%- for s in states if s.domain in kinds and s.entity_id not in out.seen and not is_hidden_entity(s.entity_id) -%}}{{%- set n.e = n.e + [[s.entity_id, s.name, s.attributes.get('device_class')]] -%}}{{%- endfor -%}}{{%- if n.e -%}}{{%- set out.r = out.r + [['', '', n.e]] -%}}{{%- endif -%}}{{{{ out.r | to_json }}}}",
        json!(KINDS)
    );
    let found = ask(d, &["/api/template".into()], Some(&json!({ "template": ask_rooms })));
    if let Some(Value::Array(a)) = found.ok().and_then(|mut v| v.pop()) {
        return Ok(Value::Array(a));
    }
    let all = ask(d, &["/api/states".into()], None)?;
    let list: Vec<Value> = all.iter().flat_map(|v| v.as_array()).flatten().filter(|s| s["entity_id"].as_str().is_some_and(id_ok)).map(|s| json!([s["entity_id"], s["attributes"]["friendly_name"], s["attributes"]["device_class"]])).collect();
    Ok(json!([["", "", list]]))
}

/// How things are now, for up to 60 of them.
fn look(d: &Door, ids: &Value) -> Result<Value, String> {
    let ids: Vec<&str> = ids.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|i| id_ok(i)).take(60).collect();
    if ids.is_empty() {
        return Ok(json!({}));
    }
    let all = ask(d, &ids.iter().map(|i| format!("/api/states/{i}")).collect::<Vec<_>>(), None)?;
    let mut out = Map::new();
    for s in all {
        let Some(id) = s["entity_id"].as_str().filter(|i| ids.contains(i)) else { continue };
        let a: Map<String, Value> = TOLD.iter().filter(|k| !s["attributes"][**k].is_null()).map(|k| (k.to_string(), s["attributes"][*k].clone())).collect();
        out.insert(id.into(), json!({ "s": s["state"], "a": a }));
    }
    Ok(Value::Object(out))
}

/// The service for an action, or nothing if that kind of thing can't do it.
fn service(id: &str, what: &str, v: Option<f64>) -> Option<(&'static str, Value)> {
    let kind = id_ok(id).then(|| id.split('.').next())??;
    let part = v.filter(|v| (0.0..=100.0).contains(v)).map(|v| v.round());
    let (name, mut data) = match (kind, what) {
        ("light" | "switch" | "fan" | "input_boolean" | "climate" | "media_player", "on") => ("turn_on", json!({})),
        ("light" | "switch" | "fan" | "input_boolean" | "climate" | "media_player", "off") => ("turn_off", json!({})),
        ("scene" | "script", "run") => ("turn_on", json!({})),
        ("button" | "input_button", "run") => ("press", json!({})),
        ("light", "level") => ("turn_on", json!({ "brightness_pct": part? })),
        ("fan", "level") => ("set_percentage", json!({ "percentage": part? })),
        ("cover", "level") => ("set_cover_position", json!({ "position": part? })),
        ("cover", "on") => ("open_cover", json!({})),
        ("cover", "off") => ("close_cover", json!({})),
        ("cover", "stop") => ("stop_cover", json!({})),
        ("media_player", "level") => ("volume_set", json!({ "volume_level": part? / 100.0 })),
        ("media_player", "play") => ("media_play_pause", json!({})),
        ("media_player", "next") => ("media_next_track", json!({})),
        ("climate", "warmth") => ("set_temperature", json!({ "temperature": v.filter(|v| (0.0..=120.0).contains(v))? })),
        _ => return None,
    };
    data["entity_id"] = json!(id);
    Some((name, data))
}

/// Answers the page. Not on the main thread.
pub fn asked(m: &Value) -> Result<String, String> {
    let d = door().ok_or("not connected")?;
    match m["do"].as_str().unwrap_or("") {
        "rooms" => rooms(&d).map(|v| v.to_string()),
        "look" => look(&d, &m["v"]).map(|v| v.to_string()),
        "act" => {
            let id = m["id"].as_str().unwrap_or("");
            let (name, data) = service(id, m["what"].as_str().unwrap_or(""), m["v"].as_f64()).ok_or("That can’t be done from here")?;
            let r = ask(&d, &[format!("/api/services/{}/{name}", id.split('.').next().unwrap_or(""))], Some(&data))?;
            // Home Assistant answers with the things that changed, or with a message when it went wrong.
            if r.first().is_some_and(Value::is_array) { Ok("null".into()) } else { Err("Home Assistant couldn’t do that".into()) }
        }
        _ => Err("unknown".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (typed, want) in [("homeassistant.local:8123", "http://homeassistant.local:8123"), (" http://192.168.1.4:8123/ ", "http://192.168.1.4:8123"), ("HTTPS://Home.Example.com", "https://home.example.com"), ("http://ha", "http://ha")] {
            assert_eq!(address(typed).as_deref(), Ok(want));
        }
        for bad in ["", "http://", "http://example.com", "http://8.8.8.8:8123", "ftp://ha", "http://ha:99999", "http://ha/api", "http://a@b.local", "http://ha\"\nurl=x", "http://ha.local.evil.com", "-K", "http://ha:80:90"] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_listed_actions() {
        assert_eq!(service("light.desk", "level", Some(40.4)), Some(("turn_on", json!({"brightness_pct": 40.0, "entity_id": "light.desk"}))));
        for (id, what, v) in [("lock.front", "off", None), ("lock.front", "on", None), ("alarm_control_panel.a", "off", None), ("light.desk", "level", Some(400.0)), ("light.desk", "level", None), ("light.Desk\"", "on", None), ("light.a/../b", "on", None), ("homeassistant.x", "restart", None), ("sensor.x", "on", None)] {
            assert_eq!(service(id, what, v), None, "{id} {what}");
        }
    }

    #[test]
    fn tokens() {
        assert!(token_ok("eyJhbGciOiJI.eyJpc3M_x.a-b"));
        for bad in ["short", "aaaaaaaaaaaaaaaaaaaaaaaa\"", "aaaaaaaaaaaa aaaaaaaaaaaa", "aaaaaaaaaaaaaaaaaaaaaaaa\n"] {
            assert!(!token_ok(bad), "{bad}");
        }
    }
}

/// For testing by hand: LEDGE_HOME="address token" cargo test home_by_hand -- --ignored --nocapture
#[cfg(test)]
#[test]
#[ignore]
fn home_by_hand() {
    for m in [json!({"do": "rooms"}), json!({"do": "look", "v": ["light.hall", "light.not_there", "lock.front", "../x"]}), json!({"do": "act", "id": "light.hall", "what": "level", "v": 40}), json!({"do": "act", "id": "lock.front", "what": "off"})] {
        println!("{m}\n  {:?}", asked(&m));
    }
}

/// Connecting for real, with the Keychain. Only for a pretend home: it ends by forgetting it.
#[cfg(test)]
#[test]
#[ignore]
fn keychain_by_hand() {
    assert!(door().is_none(), "there is a real one");
    println!("wrong token: {:?}", connect("127.0.0.1:8124", "wrong.token-for_the.pretend-home"));
    println!("nobody there: {:?}", connect("127.0.0.1:8999", "test.token-for_the.pretend-home"));
    println!("not a home: {:?}", connect("127.0.0.1:8793", "test.token-for_the.pretend-home"));
    println!("right: {:?}, {:?}", connect("127.0.0.1:8124", "test.token-for_the.pretend-home"), at());
    println!("again: {:?}", connect("127.0.0.1:8124/", "test.token-for_the.pretend-home"));
    forget();
    println!("forgotten: {:?}", at());
}
