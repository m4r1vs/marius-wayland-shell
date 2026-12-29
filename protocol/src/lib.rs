//! The messages of PROTOCOL.md, and how to send them. A message is one line of JSON with one key,
//! its name. Unknown fields are ignored, unknown messages do not parse and are skipped by the reader.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, env, io::{self, BufRead, Write}, os::unix::net::UnixStream, path::PathBuf};

pub const VERSION: u32 = 1;
/// A longer line ends the connection
pub const MAX_LINE: usize = 1 << 20;

macro_rules! message { ($($(#[$meta:meta])* $name:ident { $($(#[$field:meta])* $key:ident: $type:ty),* $(,)? })*) => { $(
    $(#[$meta])*
    #[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
    #[serde(default)]
    #[cfg_attr(feature = "strict", serde(deny_unknown_fields))]
    pub struct $name { $($(#[$field])* #[serde(skip_serializing_if = "is_default")] pub $key: $type),* }
)* } }
macro_rules! word { ($($name:ident { $first:ident $(, $rest:ident)* })*) => { $(
    #[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
    #[serde(rename_all = "lowercase")]
    pub enum $name { #[default] $first $(, $rest)* }
    /// A word from a newer version is the first one, instead of losing the whole message
    impl<'de> Deserialize<'de> for $name {
        fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
            let word = String::deserialize(from)?;
            $(if word.eq_ignore_ascii_case(stringify!($rest)) { return Ok(Self::$rest) })*
            Ok(Self::$first)
        }
    }
)* } }

fn is_default<T: Default + PartialEq>(value: &T) -> bool { *value == T::default() }

word! {
    Layout { List, Grid, Tiles, Text, Prompt }
    Input { Filter, Query, Text, Secret, None }
    Sort { Match, None }
    Accent { Primary, Secondary, Tertiary, Off }
    State { Other, Active, Urgent, Disabled }
    Reason { Error, Picked, Cancelled, Replaced, Locked, Unsupported }
}

message! {
    Action { id: String, label: String, key: Option<String>, confirm: Option<String>, danger: bool }
    Icon { name: Option<String>, app: Option<String>, path: Option<PathBuf>, text: Option<String>, color: Option<String> }
    View {
        id: String, parent: Option<String>, layout: Layout, columns: u8, lines: u8, accent: Accent,
        input: Input, sort: Sort, multi: bool, select: Option<String>, busy: bool,
        title: Option<String>, text: Option<String>, placeholder: Option<String>, other: Option<Action>, status: Option<String>, empty: Option<String>,
        icon: Option<Icon>, actions: Vec<Action>,
    }
    Row {
        id: String, title: String, subtitle: Option<String>, hint: Option<String>, keywords: Option<String>,
        icon: Option<Icon>, image: Option<PathBuf>, state: Vec<State>, section: Option<String>, actions: Vec<Action>, weight: f64,
    }
    /// Only what changes. An empty string or list removes something
    Update {
        id: String, title: Option<String>, subtitle: Option<String>, hint: Option<String>,
        icon: Option<Icon>, image: Option<PathBuf>, state: Option<Vec<State>>, actions: Option<Vec<Action>>,
    }
    Menu { v: u32, name: String, args: Vec<String>, env: BTreeMap<String, String>, cwd: Option<PathBuf>, pid: Option<u32> }
    Open { v: u32, view: Option<View> }
    Opened { v: u32, features: Vec<String> }
    Closed { reason: Reason }
    Failure { text: String }
    Empty {}
    Pick { view: String, id: String, ids: Vec<String>, action: String, query: String }
    Text { view: String, text: String }
    Back { view: String }
    Refresh { item: String }
    Dnd { by: String, on: bool }
    States { locked: Option<bool>, dnd: Option<bool>, menu: Option<String>, theme: Option<String> }
}

/// The first line of a connection. After `open`, the client is the back end of its own window
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Request { Menu(Menu), Open(Open), Get(Empty), Watch(Empty), Refresh(Refresh), Dnd(Dnd), Lock(Empty), Stats(Empty) }

/// From a back end
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ToShell { View(Box<View>), Row(Row), Rows(Vec<Row>), Update(Update), Remove(Vec<String>), Clear(Empty), Done(Empty), Error(Failure), Close(Empty) }

/// To a back end or a client
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum FromShell { Opened(Opened), Closed(Closed), Pick(Pick), Query(Text), Submit(Text), Back(Back), Ok(Empty), States(States), Stats(Failure), Error(Failure) }

impl Icon {
    pub fn name(name: &str) -> Option<Self> { Some(Self { name: Some(name.into()), ..Default::default() }) }
}
impl Action {
    pub fn new(id: &str, label: &str) -> Self { Self { id: id.into(), label: label.into(), ..Default::default() } }
}
impl Row {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self { Self { id: id.into(), title: title.into(), ..Default::default() } }
    pub fn apply(&mut self, new: Update) {
        let text = |old: &mut Option<String>, new: Option<String>| if let Some(new) = new { *old = Some(new).filter(|t| !t.is_empty()) };
        if let Some(title) = new.title { self.title = title }
        text(&mut self.subtitle, new.subtitle);
        text(&mut self.hint, new.hint);
        if new.icon.is_some() { self.icon = new.icon }
        if new.image.is_some() { self.image = new.image }
        if let Some(state) = new.state { self.state = state }
        if let Some(actions) = new.actions { self.actions = actions }
    }
}

pub fn write<T: Serialize>(mut to: impl Write, message: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    to.write_all(&line)?;
    to.flush()
}

/// The next message that we know, or `None` at the end. What is not JSON or is unknown is skipped
pub fn read<T: DeserializeOwned>(from: &mut impl BufRead) -> io::Result<Option<T>> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if io::Read::take(&mut *from, MAX_LINE as u64).read_until(b'\n', &mut line)? == 0 { return Ok(None) }
        if line.len() >= MAX_LINE { return Err(io::Error::new(io::ErrorKind::InvalidData, "a line is too long")) }
        match serde_json::from_slice(&line) {
            Ok(message) => return Ok(Some(message)),
            // Never with the line itself, it can have a password
            Err(error) if !line.trim_ascii().is_empty() => eprintln!("skipped a message: {:?} at column {}", error.classify(), error.column()),
            Err(_) => {}
        }
    }
}

pub fn socket() -> PathBuf {
    env::var_os("WAYLAND_SHELL_SOCKET").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into())).join("wayland-shell.sock"))
}

/// Connects and sends the first line
pub fn connect(request: &Request) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(socket())?;
    write(&stream, request)?;
    Ok(stream)
}

/// What a back end sends to the shell. Any thread can use it
pub fn send(message: ToShell) -> bool { write(io::stdout().lock(), &message).is_ok() }

/// Events until the window closes
pub fn events() -> impl Iterator<Item = FromShell> {
    let mut input = io::stdin().lock();
    std::iter::from_fn(move || read(&mut input).ok().flatten())
}
