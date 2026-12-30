//! All emoji, as a grid
use super::{copy, paste_it};
use crate::{history, server::Backend};
use gtk4::prelude::*;
use protocol::*;
use std::{collections::HashMap, path::PathBuf, sync::OnceLock};

/// Emoji, name and keywords, from nix/emoji.py
static EMOJI: OnceLock<Vec<Row>> = OnceLock::new();

const RECENT: &str = "recent:";
/// One line
const MOST: usize = 10;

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

fn uses() -> PathBuf { history::state("emoji.json") }

/// Up to `MOST` recently used emoji first as shortcuts, then all emoji weighted by use
fn rows(all: &[Row], weights: &HashMap<String, f64>) -> Vec<Row> {
    let mut recent: Vec<(&String, &f64)> = weights.iter().collect();
    // Two that are used as much keep their places from one time to the next
    recent.sort_by(|a, b| b.1.total_cmp(a.1).then(a.0.cmp(b.0)));
    let recent: Vec<Row> = recent.into_iter().filter_map(|(id, _)| all.iter().find(|r| r.id == *id)).take(MOST).map(|row| {
        Row { id: format!("{RECENT}{}", row.id), section: Some("Recently Used".into()), state: vec![State::Shortcut], weight: weights.get(&row.id).copied().unwrap_or_default(), ..row.clone() }
    }).collect();
    let section = (!recent.is_empty()).then(|| "All Emoji".to_string());
    let rest = all.iter().map(|row| Row { section: section.clone(), weight: weights.get(&row.id).copied().unwrap_or_default(), ..row.clone() });
    recent.into_iter().chain(rest).collect()
}

pub fn emoji(window: &Backend) {
    let all = EMOJI.get().map_or(&[][..], Vec::as_slice);
    let weights = history::used(&uses());
    window.send(ToShell::View(Box::new(View { id: "emoji".into(), placeholder: Some("Find an Emoji…".into()), layout: Layout::Grid, accent: Accent::Tertiary, ..Default::default() })));
    window.send(ToShell::Rows(rows(all, &weights)));
    window.send(ToShell::Done(Empty {}));
    let mut paste = false;
    while let Some(event) = window.next() {
        match event {
            FromShell::Pick(pick) => {
                let id = pick.id.strip_prefix(RECENT).unwrap_or(&pick.id);
                if copy(id.as_bytes()).is_err() { window.send(ToShell::Error(Failure { text: "It could not be copied".into() })); continue }
                paste = true;
                window.send(ToShell::Close(Empty {}));
                history::use_it(&uses(), id);
            }
            FromShell::Closed(_) if paste => paste_it(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recently_used_shortcuts_and_weights() {
        let all: Vec<Row> = (0..12).map(|n| Row::new(format!("e{n:02}"), format!("Emoji {n}"))).collect();
        // Without history, there is no Recently Used row or section heading
        let plain = rows(&all, &HashMap::new());
        assert_eq!(plain.len(), all.len());
        assert!(plain.iter().all(|r| r.section.is_none() && r.state.is_empty()));
        // Up to MOST recent emoji appear first as shortcuts, ordered by weight with deterministic ties, skipping unknown ids
        let mut weights: HashMap<String, f64> = (0..12).map(|n| (format!("e{n:02}"), if n == 5 { 0.9 } else if n < 3 { 0.5 } else { 0.2 })).collect();
        weights.insert("missing".into(), 1.0);
        let built = rows(&all, &weights);
        assert_eq!(built.len(), MOST + all.len());
        let first: Vec<&str> = built[..MOST].iter().map(|r| r.id.as_str()).collect();
        assert_eq!(&first[..4], ["recent:e05", "recent:e00", "recent:e01", "recent:e02"]);
        assert!(built[..MOST].iter().all(|r| r.section.as_deref() == Some("Recently Used") && r.state == [State::Shortcut]));
        assert!(built[MOST..].iter().all(|r| r.section.as_deref() == Some("All Emoji") && !r.state.contains(&State::Shortcut)));
        assert_eq!(built[MOST + 5].weight, 0.9);
    }
}
