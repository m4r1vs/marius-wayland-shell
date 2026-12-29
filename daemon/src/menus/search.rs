//! The launcher
use super::run::scope;
use crate::{history, server::Backend};
use gtk4::{gio, glib, prelude::*};
use protocol::*;
use std::{env, sync::Mutex};

/// The programs from last time by name, without how often they are used
static APPS: Mutex<Vec<Row>> = Mutex::new(Vec::new());

pub fn read_apps() -> Vec<Row> {
    let mut rows: Vec<Row> = gio::AppInfo::all().into_iter().filter(|app| app.should_show()).filter_map(|app| {
        let app = app.downcast::<gio_unix::DesktopAppInfo>().ok()?;
        let icon = app.icon().and_then(|icon| IconExt::to_string(&icon)).map(|icon| Icon { app: Some(icon.into()), ..Default::default() });
        let mut keywords: Vec<String> = app.keywords().iter().map(|k| k.to_string()).collect();
        keywords.extend(app.id().map(String::from));
        Some(Row { subtitle: app.generic_name().map(String::from).filter(|t| !t.is_empty()), icon, keywords: Some(keywords.join(" ")), ..Row::new(app.id()?, app.name()) })
    }).collect();
    rows.sort_by_cached_key(|row| row.title.to_lowercase());
    APPS.lock().expect("apps").clone_from(&rows);
    rows
}

pub fn search(window: &Backend) {
    window.send(ToShell::View(Box::new(View { id: "search".into(), placeholder: Some("Launch a Program…".into()), ..Default::default() })));
    let old = APPS.lock().expect("apps").clone();
    let weights = history::weights();
    window.send(ToShell::Rows(history::order(old.clone(), &weights)));
    let new = read_apps();
    if new != old { window.send(ToShell::Clear(Empty {})); window.send(ToShell::Rows(history::order(new, &weights))); }
    window.send(ToShell::Done(Empty {}));
    while let Some(event) = window.next() {
        let FromShell::Pick(pick) = event else { continue };
        window.send(ToShell::Close(Empty {}));
        let Some(app) = gio_unix::DesktopAppInfo::new(&pick.id) else { continue };
        match launch(&app) { Ok(()) => history::started(&pick.id), Err(error) => eprintln!("could not start {}: {error}", pick.id) }
    }
}

/// Without what is only meant for the shell. The pictures would be loaded by our version of librsvg otherwise
fn context() -> gio::AppLaunchContext {
    let context = gio::AppLaunchContext::new();
    for (name, _) in env::vars_os() {
        if name == "GDK_PIXBUF_MODULE_FILE" || name.to_string_lossy().starts_with("WAYLAND_SHELL_") { context.unsetenv(name) }
    }
    context
}

fn launch(app: &gio_unix::DesktopAppInfo) -> Result<(), glib::Error> {
    let context = context();
    let name = app.name();
    context.connect_launched(move |_, _, about| {
        let pid = glib::VariantDict::new(Some(about)).lookup::<i32>("pid").ok().flatten();
        // One that D-Bus has started has a unit already, and no process of ours
        if let Some(pid) = pid.filter(|pid| *pid > 0) && let Err(error) = scope(pid as u32, &name) { eprintln!("no scope for {name}: {error}") }
    });
    app.launch(&[], Some(&context))
}
