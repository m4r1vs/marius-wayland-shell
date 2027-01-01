//! Colors, type and the style sheet of the shell.
//!
//! [`install`] loads the sheet for a display. It reaches only widgets with one of two classes, so that a program can have
//! a sheet of its own next to it. With the usual `STYLE_PROVIDER_PRIORITY_APPLICATION` that one wins where both say something:
//!
//! - [`SCOPE`]: the widget and all that is in it. It is for the field that one types in, with `search` as its other class.
//!   Text in there has the font and the weight of the shell, and the classes of its type: `title`, `subtitle`, `hint`, `caption`, `detail`, `heading`, and `text` in a `body`.
//! - [`SURFACE`]: the widget alone, whatever is in it. [`panel`] has it, as the answer in a panel can belong to another sheet.
//!   A window with it and the shell's `picker` is transparent.
//!
//! The color roles are there for every sheet, with a name that no other has: `var(--shell-primary)`, `var(--shell-surface-container)`.
//! In a field or a panel also `--shell-accent`, `--shell-on-accent`, `--shell-accent-container` and `--shell-on-accent-container`.
//!
//! All programs are told the same by their environment: `WAYLAND_SHELL_THEME` is a file with the roles of Material 3 for `dark` and
//! `light` (without it `~/.config/wayland-shell/theme.json`, and without that colors that are built in), `WAYLAND_SHELL_FONT` are
//! font families as in CSS, and `WAYLAND_SHELL_MOTION` is for [`spring::motion`](crate::spring::motion).
use crate::spring::{animated, motion};
use gtk4::{Settings, gdk, gio, glib, prelude::*};
use protocol::Accent;
use std::{cell::RefCell, collections::HashMap, env, fmt::Write, fs, path::PathBuf};

/// Class of a widget that looks like the shell, with all that is in it
pub const SCOPE: &str = "wayland-shell";
/// Class of a widget that looks like the shell, without what is in it
pub const SURFACE: &str = "wayland-shell-surface";

thread_local! {
    /// The colors of the theme by their role, dark mode flag, and generation counter.
    static THEME: RefCell<(bool, u64, HashMap<String, String>)> = RefCell::default();
}
/// A role like `on-surface` as a color of CSS, for what no sheet draws. Gray if the theme does not have it. Only on the thread of GTK
pub fn color(role: &str) -> String { THEME.with_borrow(|(_, _, all)| all.get(role).cloned()).unwrap_or_else(|| "#888888".into()) }
/// Whether the colors are the dark ones
pub fn is_dark() -> bool { THEME.with_borrow(|(dark, _, _)| *dark) }
/// Another number for each change of the colors, for what was made with old ones
pub fn version() -> u64 { THEME.with_borrow(|(_, version, _)| *version) }

/// The panel of a menu. What is in it keeps its own style, see [`SURFACE`]
pub fn panel() -> gtk4::Box {
    let panel = gtk4::Box::builder().css_classes(["panel", SURFACE]).orientation(gtk4::Orientation::Vertical).build();
    if !animated() { panel.add_css_class("still") }
    panel
}

/// The group of roles that a field or a panel takes its accent from
pub fn set_accent(widget: &impl IsA<gtk4::Widget>, accent: Accent) {
    for (class, on) in [("secondary", accent == Accent::Secondary), ("tertiary", accent == Accent::Tertiary), ("off", accent == Accent::Off)] {
        if on { widget.add_css_class(class) } else { widget.remove_css_class(class) }
    }
}

/// The colors of the current mode as variables, in front of the static style sheet and `more` of it
fn style(theme: &str, more: &str) -> Option<String> {
    let dark = Settings::default().is_some_and(|s| s.gtk_interface_color_scheme() == gtk4::InterfaceColorScheme::Dark);
    let json: serde_json::Value = serde_json::from_str(theme).ok()?;
    let roles = json[if dark { "dark" } else { "light" }].as_object()?;
    let map: HashMap<String, String> = roles.iter().filter_map(|(role, color)| Some((role.clone(), color.as_str()?.to_string()))).collect();
    THEME.with_borrow_mut(|(was_dark, version, colors)| (*was_dark, *version, *colors) = (dark, *version + 1, map));
    let vars: String = roles.iter().filter_map(|(role, color)| Some(format!("--{role}:{};", color.as_str()?))).collect();
    // Behind pictures with transparent parts, whatever the mode is
    let paper = format!(
        "--paper:{};--night:{};--md-card:{};",
        json["light"]["surface"].as_str().unwrap_or("#fff"),
        json["dark"]["surface-container-high"].as_str().unwrap_or("#222"),
        if dark {
            json["dark"]["surface-container-high"].as_str().unwrap_or("#262b26")
        } else {
            json["light"]["surface-container-lowest"].as_str().unwrap_or("#ffffff")
        }
    );
    let font = env::var("WAYLAND_SHELL_FONT").unwrap_or_else(|_| "sans-serif".into());
    let rules = scoped(&format!("* {{ font-family: {font}, \"Symbols Nerd Font\"; }}\n{}\n{more}", include_str!("style.css")));
    Some(format!(":root {{ {vars} {paper} --corners: {}; }}\n{rules}", motion().corners).replace("--", "--shell-"))
}

/// What can have one of both classes itself: the window, the two pieces of a menu with their accents, and any box for the
/// font. Everything else is somewhere in them. With all three forms for each rule, GTK takes twice as long to read the sheet
const ROOTS: [&str; 8] = ["*", "window", ".search", ".panel", ".secondary", ".tertiary", ".off", ".still"];

/// The rules of a sheet, each only for widgets in [`SCOPE`] and for [`SURFACE`]s. GTK has no `@scope` and no nesting. All of them
/// get one class more, so which of two wins stays the same
fn scoped(css: &str) -> String {
    // Comments can have a brace or a comma in them
    let css: String = css.split("/*").enumerate().map(|(i, part)| if i == 0 { part } else { part.split_once("*/").map_or("", |(_, after)| after) }).collect();
    let mut rest = css.as_str();
    let mut out = String::with_capacity(3 * rest.len());
    while let Some(open) = rest.find('{') {
        let mut depth = 0;
        let end = rest.char_indices().find(|(_, c)| { depth += match c { '{' => 1, '}' => -1, _ => 0 }; *c == '}' && depth == 0 }).map_or(rest.len(), |(at, c)| at + c.len_utf8());
        let (selectors, block) = (rest[..open].trim(), &rest[open..end]);
        if selectors.starts_with('@') { let _ = writeln!(out, "{selectors} {block}"); } else {
            let all: Vec<String> = selectors.split(',').map(|s| {
                let s = s.trim();
                let (first, then) = s.split_at(s.find([' ', '>', '+', '~']).unwrap_or(s.len()));
                let mut all = format!(".{SCOPE} {s}");
                if ROOTS.contains(&first) {
                    let _ = write!(all, ", {first}.{SCOPE}{then}");
                    // Not what is meant for everything, as fonts are inherited by what is in the surface
                    if then.is_empty() && first != "*" { let _ = write!(all, ", {first}.{SURFACE}"); }
                }
                all
            }).collect();
            let _ = writeln!(out, "{} {block}", all.join(", "));
        }
        rest = &rest[end..];
    }
    out
}

/// Follows the theme for as long as it is kept
#[must_use = "without it, changes of the theme are not seen"]
pub struct Theme { _file: gio::FileMonitor }

/// Loads the style sheet with the colors of the theme, and again when its file or the dark mode of the system changes
pub fn install(display: &gdk::Display) -> Theme { follow(display, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION - 1, "") }

/// The same with another priority and with `more` rules. The shell has those for Markdown, and it has no sheet next to it
pub(crate) fn follow(display: &gdk::Display, priority: u32, more: &'static str) -> Theme {
    let path = env::var_os("WAYLAND_SHELL_THEME").map_or_else(|| config("theme.json"), PathBuf::from);
    let css = gtk4::CssProvider::new();
    css.connect_parsing_error(|_, at, error| eprintln!("css {}: {error}", at.to_str()));
    gtk4::style_context_add_provider_for_display(display, &css, priority);
    css.load_from_string(&style(include_str!("theme.json"), more).expect("the theme that is built in"));
    let file = gio::File::for_path(&path);
    // One that is only half written does not parse and is ignored, a later event follows
    let load = move || if let Some(text) = fs::read_to_string(&path).ok().as_deref().and_then(|text| style(text, more)) { css.load_from_string(&text) };
    load();
    let monitor = file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).expect("file monitor");
    let again = load.clone();
    monitor.connect_changed(move |_, _, _, _| again());
    if let Some(settings) = Settings::default() { settings.connect_gtk_interface_color_scheme_notify(move |_| load()); }
    Theme { _file: monitor }
}

/// A file of the user's configuration
pub(crate) fn config(name: &str) -> PathBuf { glib::user_config_dir().join("wayland-shell").join(name) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_only_reach_what_asks_for_them() {
        let rule = |css| scoped(css).trim_end().replace(SURFACE, "one").replace(SCOPE, "all");
        assert_eq!(rule("* { a: b; }"), ".all *, *.all { a: b; }", "nothing that what is in a surface inherits");
        assert_eq!(rule("/* { , */ .panel{ a: b; }"), ".all .panel, .panel.all, .panel.one { a: b; }");
        assert_eq!(rule(".a:not(.b) > c:first-child, .d + e { }"), ".all .a:not(.b) > c:first-child, .all .d + e { }");
        assert_eq!(rule(".search blob { }"), ".all .search blob, .search.all blob { }");
        assert_eq!(rule("@keyframes x { from { a: b; } }"), "@keyframes x { from { a: b; } }");
    }

    /// One that is not in the sheet any more would be seen by nobody
    #[test]
    fn the_whole_sheet_is_there() {
        let (css, blocks) = (concat!(include_str!("style.css"), include_str!("markdown.css")), |css: &str| css.matches(['{', '}']).count());
        assert_eq!(blocks(&scoped(css)), blocks(css));
        assert!(scoped(css).lines().all(|line| line.contains(SCOPE) || line.starts_with("@keyframes") || !line.contains('{') || line.starts_with(' ')), "a rule for everybody");
    }
}
