//! Every example of PROTOCOL.md has to be a message, without unknown fields: cargo test -p wayland-shell-protocol --features strict
use serde_json::Value;
use wayland_shell_protocol::*;

/// What is in `from` but not in `to`. Numbers and words that are the default count too, so an example has none
fn lost(from: &Value, to: &Value) -> Option<String> {
    match (from, to) {
        (Value::Object(from), Value::Object(to)) => from.iter().find_map(|(key, value)| match to.get(key) { Some(now) => lost(value, now), None => (value != "").then(|| key.clone()) }),
        (Value::Array(from), Value::Array(to)) => from.iter().zip(to).find_map(|(from, to)| lost(from, to)),
        _ => (from != to).then(|| from.to_string()),
    }
}

#[test]
fn examples() {
    let (mut json, mut n) = (false, 0);
    for line in include_str!("../../docs/PROTOCOL.md").lines() {
        if line.starts_with("```") { json = line == "```json"; continue }
        if !json { continue }
        let known = [serde_json::from_str::<Request>(line).map(|m| serde_json::to_string(&m)), serde_json::from_str::<ToShell>(line).map(|m| serde_json::to_string(&m)),
            serde_json::from_str::<FromShell>(line).map(|m| serde_json::to_string(&m))];
        assert!(known.iter().any(Result::is_ok), "{line}\n{known:?}");
        // An unknown word becomes the default, which is not sent, so a typo would be missing here
        let kept = known.into_iter().flatten().flatten().any(|again| lost(&serde_json::from_str(line).expect("json"), &serde_json::from_str(&again).expect("json")).is_none());
        assert!(kept, "{line}: something in it is not known");
        n += 1;
    }
    assert!(n > 40, "{n}");
}
