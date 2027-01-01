//! A window of another program that looks like the shell: the field and a panel, with an answer that has a style sheet of its
//! own. Enter answers, Esc ends it. In a sandbox, or it opens in your session:
//! `cargo run -p wayland-shell-daemon --example overlay --no-default-features`
use gtk4::{gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{io::BufReader, time::Duration};
use wayland_shell_daemon::{Field, blob::Shape, canvas::Canvas, field, panel, protocol::{self, Empty, FromShell, Icon, Request}, theme};

/// It has the names of the shell in it on purpose. Neither of both sheets changes what the other one draws
const OWN: &str = "
:root { --primary: #4527a0; --surface: red; }
.answer { padding: 20px 24px; font-family: serif; font-size: 20px; font-weight: 400; }
.answer .title { font-size: 28px; color: var(--primary); }
.answer .badge { padding: 2px 10px; border-radius: 12px; background: var(--shell-tertiary-container); color: var(--shell-on-tertiary-container); }
.search { background: red; }
";

fn main() -> glib::ExitCode {
    let app = gtk4::Application::builder().flags(gtk4::gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_activate(open);
    app.run()
}

fn open(app: &gtk4::Application) {
    let display = gdk::Display::default().expect("a display");
    let theme = theme::install(&display);
    let css = gtk4::CssProvider::new();
    css.load_from_string(OWN);
    gtk4::style_context_add_provider_for_display(&display, &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);

    let text = gtk4::Text::builder().placeholder_text("Ask something…").hexpand(true).build();
    let field = Field::new(&text);
    field.set_icon(Icon::name("edit").as_ref(), false);
    field.set_hint(Some("This window is not one of the shell"));
    let (answer, panel) = (gtk4::Box::builder().css_classes(["answer"]).orientation(gtk4::Orientation::Vertical).spacing(8).build(), panel());
    // With `max_width_chars` a long text has more lines and does not make the window wider
    let label = |text: &str, class: &str| gtk4::Label::builder().label(text).css_classes([class]).xalign(0.0).wrap(true).max_width_chars(1).build();
    let title = label("An answer", "title");
    answer.append(&title);
    answer.append(&label("It is in a panel of the shell and keeps the type and the colors of the program that it belongs to.", "prose"));
    let badge = gtk4::Label::builder().label("With a color of the shell").css_classes(["badge"]).halign(gtk4::Align::Start).build();
    answer.append(&badge);
    panel.append(&answer);

    let content = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(field::PAD).width_request(field::WIDTH).build();
    content.append(&field.root);
    content.append(&panel);
    // The surface is as large as the monitor, and clicks beside the two pieces reach the windows below
    let window = gtk4::Window::builder().application(app).css_classes([theme::SURFACE]).child(&Canvas::new(&content, 480)).build();
    window.init_layer_shell();
    window.set_namespace(Some("shell-example"));
    window.set_layer(Layer::Overlay);
    window.set_exclusive_zone(-1);
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] { window.set_anchor(edge, true) }

    text.connect_changed(move |text| field.cookie.set_shape(Shape { turn: 0.12 * f64::from(text.text_length()), ..field::COOKIE }, true));
    text.connect_activate(move |text| { title.set_text(&text.text()); text.set_text("") });
    let keys = gtk4::EventControllerKey::new();
    let this = window.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        // The theme is followed for as long as the window is there
        let _ = &theme;
        if key == gdk::Key::Escape { this.close(); return glib::Propagation::Stop }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    close_menu();
    window.present();
}

/// Two windows cannot have the keyboard, so the menu of the shell goes first. A shell that does not run, is too old to know this
/// or takes too long does not matter
fn close_menu() {
    let Ok(shell) = protocol::connect(&Request::Close(Empty {})) else { return };
    let _ = shell.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = protocol::read::<FromShell>(&mut BufReader::new(shell));
}
