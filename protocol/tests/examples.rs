//! Every example of PROTOCOL.md has to be a message, without unknown fields: cargo test -p wayland-shell-protocol --features strict
use wayland_shell_protocol::*;

#[test]
fn examples() {
    let (mut json, mut n) = (false, 0);
    for line in include_str!("../../docs/PROTOCOL.md").lines() {
        if line.starts_with("```") { json = line == "```json"; continue }
        if !json { continue }
        let known = [serde_json::from_str::<Request>(line).map(|m| serde_json::to_string(&m)), serde_json::from_str::<ToShell>(line).map(|m| serde_json::to_string(&m)),
            serde_json::from_str::<FromShell>(line).map(|m| serde_json::to_string(&m))];
        assert!(known.iter().any(Result::is_ok), "{line}\n{known:?}");
        n += 1;
    }
    assert!(n > 25, "{n}");
}
