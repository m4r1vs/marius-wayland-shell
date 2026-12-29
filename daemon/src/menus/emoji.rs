//! All emoji, as a grid
use super::{copy, paste_it};
use crate::server::Backend;
use gtk4::prelude::*;
use protocol::*;
use std::sync::OnceLock;

/// Emoji, name and keywords, from nix/emoji.py
static EMOJI: OnceLock<Vec<Row>> = OnceLock::new();

/// Without those that the font does not have yet, which would be empty boxes
pub fn read_emoji(context: &gtk4::pango::Context) {
    let font = context.load_font(&gtk4::pango::FontDescription::from_string("emoji 34"));
    let drawn = |c: char| matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{20e3}') || font.as_ref().is_none_or(|font| font.has_char(c));
    let rows = include_str!(env!("WAYLAND_SHELL_EMOJI")).lines().filter_map(|line| {
        let mut parts = line.split('\t');
        let (emoji, name, words) = (parts.next()?, parts.next()?, parts.next()?);
        let icon = Icon { text: Some(emoji.into()), ..Default::default() };
        emoji.chars().all(drawn).then(|| Row { icon: Some(icon), keywords: Some(words.into()), ..Row::new(emoji, name) })
    });
    let _ = EMOJI.set(rows.collect());
}

pub fn emoji(window: &Backend) {
    window.send(ToShell::View(Box::new(View { id: "emoji".into(), placeholder: Some("Find an Emoji…".into()), layout: Layout::Grid, accent: Accent::Tertiary, ..Default::default() })));
    window.send(ToShell::Rows(EMOJI.get().cloned().unwrap_or_default()));
    window.send(ToShell::Done(Empty {}));
    let mut paste = false;
    while let Some(event) = window.next() {
        match event {
            FromShell::Pick(pick) if copy(pick.id.as_bytes()).is_ok() => { paste = true; window.send(ToShell::Close(Empty {})); }
            FromShell::Pick(_) => { window.send(ToShell::Error(Failure { text: "It could not be copied".into() })); }
            FromShell::Closed(_) if paste => paste_it(),
            _ => {}
        }
    }
}
