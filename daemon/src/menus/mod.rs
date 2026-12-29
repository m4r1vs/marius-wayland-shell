//! Menus of the shell itself. They are back ends like all others, only without a process.
mod clipboard;
mod emoji;
mod run;
mod search;

pub use {emoji::read_emoji, search::read_apps};
use crate::server::Backend;
use std::{env, io::{self, Write}, process::{Command, Stdio}};

pub fn find(name: &str) -> Option<fn(&Backend)> {
    match name { "search" => Some(search::search), "clipboard" => Some(clipboard::clipboard), "emoji" => Some(emoji::emoji), _ => None }
}

/// The focus is back where it was by now
fn paste_it() {
    if let Ok(command) = env::var("WAYLAND_SHELL_PASTE") { let _ = Command::new("sh").args(["-c", &command]).status(); }
}

fn copy(data: &[u8]) -> io::Result<()> {
    let mut command = Command::new("wl-copy");
    if !data.contains(&0) { command.args(["--type", "text/plain"]); }
    pipe(&mut command, data)
}
fn pipe(command: &mut Command, data: &[u8]) -> io::Result<()> {
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    child.stdin.take().expect("piped").write_all(data)?;
    if child.wait()?.success() { Ok(()) } else { Err(io::Error::other("failed")) }
}
