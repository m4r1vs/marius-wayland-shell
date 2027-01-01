//! The shell. One process that draws everything; for now the menus.
use crate::{history, markdown, menus, picker, server, theme};
use gtk4::{gdk, gio, glib, prelude::*};
use std::thread;

unsafe extern "C" { fn mallopt(option: i32, value: i32) -> i32; }

/// All that the program does, until it ends
pub fn run() -> glib::ExitCode {
    // M_ARENA_MAX. glibc keeps memory for each of the many short threads otherwise, and it grows with every menu
    unsafe { mallopt(-8, 2); }
    let app = gtk4::Application::builder().flags(gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_activate(|app| {
        let theme = theme::follow(&gdk::Display::default().expect("display"), gtk4::STYLE_PROVIDER_PRIORITY_USER, include_str!("markdown.css"));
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
                    server::Event::Close(to) => picker.dismiss(to),
                }
            }
        });
    });
    // Without the arguments, GTK would take them as files
    app.run_with_args::<&str>(&[])
}
