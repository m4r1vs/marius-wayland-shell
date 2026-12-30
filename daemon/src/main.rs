//! The shell. One process that draws everything; for now the menus.
mod blob;
mod body;
mod canvas;
mod cell;
mod chart;
mod history;
mod markdown;
mod menus;
mod meter;
mod pane;
mod photo;
mod picker;
mod server;
mod spring;
mod stage;
mod steps;

use gtk4::{Settings, gdk, gio, glib, prelude::*};
use spring::motion;
use std::{collections::HashMap, env, fs, path::PathBuf, thread};

/// The colors of the current mode as variables, in front of the static style sheet
fn style(theme: &str) -> Option<String> {
    let dark = Settings::default().is_some_and(|s| s.gtk_interface_color_scheme() == gtk4::InterfaceColorScheme::Dark);
    let json: serde_json::Value = serde_json::from_str(theme).ok()?;
    let roles = json[if dark { "dark" } else { "light" }].as_object()?;
    let map: HashMap<String, String> = roles.iter().filter_map(|(role, color)| Some((role.clone(), color.as_str()?.to_string()))).collect();
    pane::set_theme(dark, map);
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
    Some(format!(":root {{ {vars} {paper} --corners: {}; }}\n* {{ font-family: {font}, \"Symbols Nerd Font\"; }}\n{}", motion().corners, include_str!("style.css")))
}

/// `theme.json` has the color roles of Material 3 for `dark` and `light`. A new file is used at once
fn watch_theme(display: &gdk::Display) -> gio::FileMonitor {
    let path = env::var_os("WAYLAND_SHELL_THEME").map_or_else(|| server::config("theme.json"), PathBuf::from);
    let css = gtk4::CssProvider::new();
    css.connect_parsing_error(|_, at, error| eprintln!("css {}: {error}", at.to_str()));
    gtk4::style_context_add_provider_for_display(display, &css, gtk4::STYLE_PROVIDER_PRIORITY_USER);
    css.load_from_string(&style(include_str!("theme.json")).expect("the theme that is built in"));
    let file = gio::File::for_path(&path);
    // One that is only half written does not parse and is ignored, a later event follows
    let load = move || if let Some(text) = fs::read_to_string(&path).ok().as_deref().and_then(style) { css.load_from_string(&text) };
    load();
    let monitor = file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).expect("file monitor");
    let again = load.clone();
    monitor.connect_changed(move |_, _, _, _| again());
    if let Some(settings) = Settings::default() { settings.connect_gtk_interface_color_scheme_notify(move |_| load()); }
    monitor
}

unsafe extern "C" { fn mallopt(option: i32, value: i32) -> i32; }

fn main() -> glib::ExitCode {
    // M_ARENA_MAX. glibc keeps memory for each of the many short threads otherwise, and it grows with every menu
    unsafe { mallopt(-8, 2); }
    let app = gtk4::Application::builder().flags(gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_activate(|app| {
        let theme = watch_theme(&gdk::Display::default().expect("display"));
        let picker = picker::Picker::new(app);
        menus::read_emoji(&picker.pango());
        let (window, events) = async_channel::unbounded();
        let warm = window.clone();
        if let Err(error) = server::listen(window) { eprintln!("{error}"); std::process::exit(1) }
        markdown::warm_up();
        thread::spawn(move || { let mut rows = history::order(menus::read_apps(), &history::weights()); rows.truncate(12); let _ = warm.send_blocking(server::Event::Warm(rows)); });
        glib::spawn_future_local(async move {
            let _keep = theme;
            while let Ok(event) = events.recv().await {
                match event {
                    server::Event::Open { session, name, given, view, to, at } => picker.open(session, name, given, view, to, at),
                    server::Event::Message(session, message) => picker.message(session, message),
                    server::Event::Warm(rows) => picker.warm(rows),
                    server::Event::End(session, error) => picker.ended(session, error),
                    server::Event::Stats(to) => { let _ = to.try_send(protocol::FromShell::Stats(protocol::Failure { text: picker.stats() })); }
                }
            }
        });
    });
    // Without the arguments, GTK would take them as files
    app.run_with_args::<&str>(&[])
}
