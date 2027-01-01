//! The program of the shell. All of it is in the library, see lib.rs
fn main() -> gtk4::glib::ExitCode { wayland_shell_daemon::run() }
