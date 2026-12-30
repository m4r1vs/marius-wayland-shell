//! Menus of the shell itself. They are back ends like all others, only without a process.
#[cfg(feature = "bluetooth")]
mod bluetooth;
mod bus;
mod clipboard;
mod emoji;
mod notify;
#[cfg(feature = "power")]
mod power;
mod run;
mod search;
#[cfg(feature = "ssh")]
mod ssh;
#[cfg(feature = "wifi")]
mod wifi;
#[cfg(test)]
pub mod test;

pub use {emoji::read_emoji, search::read_apps};
use crate::server::Backend;
#[cfg(any(feature = "bluetooth", feature = "wifi"))]
use protocol::{Icon, Part};
use std::{env, io::{self, Write}, process::{Command, Stdio}};

/// A menu runs in a thread of its own until its window is closed, so it may block, and it must not touch GTK
pub struct Builtin { pub run: fn(&Backend), /** It gets its part of settings.json */ pub settings: bool }

/// This machine, in a line of what is connected
#[cfg(any(feature = "bluetooth", feature = "wifi"))]
fn here() -> Part { Part { icon: Icon::name("laptop"), title: Some("This computer".into()), ..Default::default() } }

/// Only those that are written: `READY` is in the file of each menu
pub fn find(name: &str) -> Option<Builtin> {
    let (run, settings, ready): (fn(&Backend), bool, bool) = match name {
        "search" => (search::search, false, true),
        "clipboard" => (clipboard::clipboard, false, true),
        "emoji" => (emoji::emoji, false, true),
        #[cfg(feature = "power")]
        "power" => (power::power, true, power::READY),
        #[cfg(feature = "ssh")]
        "ssh" => (ssh::ssh, true, ssh::READY),
        #[cfg(feature = "bluetooth")]
        "bluetooth" => (bluetooth::bluetooth, false, bluetooth::READY),
        #[cfg(feature = "wifi")]
        "wifi" => (wifi::wifi, false, wifi::READY),
        _ => return None,
    };
    ready.then_some(Builtin { run, settings })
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
