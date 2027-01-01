//! The client. A plain binary without GTK, as it runs for each key press.
use protocol::*;
use serde::Serialize;
use std::{collections::BTreeMap, env, fmt::Display, io::{self, BufRead, BufReader, Write}, net::Shutdown, process::{Command, ExitCode, Stdio}, thread};

const HELP: &str = "\
wayland-shell daemon                    the shell itself
wayland-shell menu NAME [ARG]…          open a menu; exits once it is open, with --wait when it is closed
wayland-shell pick [OPTION]…            a list from stdin, the choice on stdout; 1 if cancelled, 2 if it could not open
    --placeholder TEXT  --status TEXT  --icon NAME  --columns N  --grid  --multi  --text  --secret  --accent ROLE
    --other LABEL   what is typed can be chosen too, whether it is a row or not
    --json          {\"id\": …} for a row, {\"text\": …} for typed text, {\"ids\": […]} with --multi
wayland-shell run PROGRAM [ARG]…        a back end that is not registered
wayland-shell close                     close the menu that is open; exits once the keyboard is free
wayland-shell get | watch               states as JSON: locked, dnd, menu, theme
wayland-shell refresh ITEM              an item of the bar has something new
wayland-shell dnd NAME on|off           do not disturb, for as long as NAME wants it
wayland-shell lock";

fn fail(text: impl Display) -> ExitCode { eprintln!("wayland-shell: {text}"); ExitCode::from(2) }

/// Prints what comes back
fn ask(request: Request) -> io::Result<ExitCode> {
    let mut from = BufReader::new(connect(&request)?);
    while let Some(message) = read::<FromShell>(&mut from)? {
        match message {
            FromShell::Error(error) => return Ok(fail(error.text)),
            FromShell::Stats(stats) => print!("{}", stats.text),
            FromShell::States(_) => write(io::stdout().lock(), &message)?,
            _ => {}
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn menu(mut args: Vec<String>) -> io::Result<ExitCode> {
    let wait = args.first().is_some_and(|a| a == "--wait");
    if wait { args.remove(0); }
    if args.is_empty() { return Ok(fail(HELP)) }
    let name = args.remove(0);
    // The shell only passes on what the menu is registered for
    let env = env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect::<BTreeMap<_, _>>();
    let request = Menu { v: VERSION, name, args, env, cwd: env::current_dir().ok(), pid: Some(std::process::id()) };
    let mut from = BufReader::new(connect(&Request::Menu(request))?);
    while let Some(message) = read(&mut from)? {
        match message {
            FromShell::Error(error) => return Ok(fail(error.text)),
            FromShell::Opened(_) if !wait => return Ok(ExitCode::SUCCESS),
            FromShell::Closed(closed) => return Ok(if closed.reason == Reason::Picked { ExitCode::SUCCESS } else { ExitCode::FAILURE }),
            _ => {}
        }
    }
    Ok(fail("the shell ended"))
}

/// What `pick --json` prints
#[derive(Serialize)]
enum Chosen { #[serde(rename = "id")] Row(String), #[serde(rename = "text")] Text(String), #[serde(rename = "ids")] Rows(Vec<String>) }

fn pick(args: Vec<String>) -> io::Result<ExitCode> {
    let mut view = View { id: "pick".into(), ..Default::default() };
    let mut json = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| io::Error::other(format!("{arg} needs a value")));
        match arg.as_str() {
            "--placeholder" => view.placeholder = Some(value()?),
            "--status" => view.status = Some(value()?),
            "--columns" => view.columns = value()?.parse().map_err(io::Error::other)?,
            "--accent" => view.accent = match value()?.as_str() { "secondary" => Accent::Secondary, "tertiary" => Accent::Tertiary, _ => Accent::Primary },
            "--icon" => view.icon = Icon::name(&value()?),
            "--other" => view.other = Some(Other::new("other", &value()?, When::Always)),
            "--json" => json = true,
            "--multi" => view.multi = true,
            "--grid" => view.layout = Layout::Grid,
            "--text" => (view.input, view.layout) = (Input::Text, Layout::Prompt),
            "--secret" => (view.input, view.layout) = (Input::Secret, Layout::Prompt),
            _ => return Ok(fail(format!("unknown option {arg}"))),
        }
    }
    let (rows, multi) = (view.layout != Layout::Prompt, view.multi);
    let stream = connect(&Request::Open(Open { v: VERSION, view: Some(view) }))?;
    let to = stream.try_clone()?;
    if rows { thread::spawn(move || rows_from_stdin(to)); }
    let mut from = BufReader::new(stream);
    while let Some(message) = read(&mut from)? {
        let chosen = match message {
            FromShell::Error(error) => return Ok(fail(error.text)),
            // Text that is no row. With marked rows, those are meant
            FromShell::Pick(pick) if pick.id.is_empty() && pick.action == "other" && pick.ids.is_empty() => Chosen::Text(pick.query),
            FromShell::Pick(pick) if pick.ids.is_empty() && !(json && multi) => Chosen::Row(pick.id),
            FromShell::Pick(pick) => Chosen::Rows(if pick.ids.is_empty() { vec![pick.id] } else { pick.ids }),
            FromShell::Submit(text) => Chosen::Text(text.text),
            FromShell::Closed(_) => return Ok(ExitCode::FAILURE),
            _ => continue,
        };
        println!("{}", if json { serde_json::to_string(&chosen)? } else { match chosen { Chosen::Row(text) | Chosen::Text(text) => text, Chosen::Rows(ids) => ids.join("\n") } });
        write(from.get_ref(), &ToShell::Close(Empty {}))?;
        // Not before the window is gone, as the next step may need the focus
        while read::<FromShell>(&mut from)?.is_some_and(|m| !matches!(m, FromShell::Closed(_))) {}
        return Ok(ExitCode::SUCCESS);
    }
    Ok(ExitCode::FAILURE)
}

/// Messages as they are, everything else is a plain row. In batches of what is there
fn rows_from_stdin(to: impl Write) -> io::Result<()> {
    let (mut input, mut to) = (BufReader::with_capacity(1 << 16, io::stdin()), io::BufWriter::with_capacity(1 << 16, to));
    let mut line = String::new();
    while { line.clear(); input.read_line(&mut line)? > 0 } {
        let text = line.trim_end_matches(['\n', '\r']);
        if text.starts_with("{\"") && text.ends_with('}') { writeln!(to, "{text}")? }
        else { write(&mut Unflushed(&mut to), &ToShell::Row(Row::new(text, text)))? }
        if input.buffer().is_empty() { to.flush()? }
    }
    write(&mut to, &ToShell::Done(Empty {}))
}
struct Unflushed<W>(W);
impl<W: Write> Write for Unflushed<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> { self.0.write(data) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn run(args: Vec<String>) -> io::Result<ExitCode> {
    let Some((program, args)) = args.split_first() else { return Ok(fail(HELP)) };
    let stream = connect(&Request::Open(Open { v: VERSION, view: None }))?;
    let mut child = Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let (mut stdin, mut stdout) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
    let mut to = stream.try_clone()?;
    thread::spawn(move || { let _ = io::copy(&mut stdout, &mut to); let _ = to.shutdown(Shutdown::Write); });
    let mut from = BufReader::new(stream);
    // Unread and unbuffered. Without a window there is no input any more, so the back end ends
    loop {
        let data = from.fill_buf()?;
        let n = data.len();
        if n == 0 || stdin.write_all(data).and_then(|_| stdin.flush()).is_err() { break }
        from.consume(n);
    }
    drop(stdin);
    Ok(child.wait()?.code().map_or(ExitCode::FAILURE, |code| ExitCode::from(code as u8)))
}

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let command = if args.is_empty() { String::new() } else { args.remove(0) };
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match (command.as_str(), words.as_slice()) {
        ("daemon", _) => {
            use std::os::unix::process::CommandExt;
            let daemon = env::current_exe().map(|exe| exe.with_file_name("wayland-shell-daemon"));
            daemon.and_then(|daemon| Err(Command::new(daemon).args(&args).exec()))
        }
        ("menu", _) => menu(args),
        ("pick", _) => pick(args),
        ("run", _) => run(args),
        ("get", []) => ask(Request::Get(Empty {})),
        ("watch", []) => ask(Request::Watch(Empty {})),
        ("stats", []) => ask(Request::Stats(Empty {})),
        ("close", []) => ask(Request::Close(Empty {})),
        ("lock", []) => ask(Request::Lock(Empty {})),
        ("refresh", [item]) => ask(Request::Refresh(Refresh { item: item.to_string() })),
        ("dnd", [by, on @ ("on" | "off")]) => ask(Request::Dnd(Dnd { by: by.to_string(), on: *on == "on" })),
        ("help" | "--help" | "-h", _) => { println!("{HELP}"); return ExitCode::SUCCESS }
        _ => return fail(HELP),
    };
    result.unwrap_or_else(fail)
}
