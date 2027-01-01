//! The messages of PROTOCOL.md, and how to send them. A message is one line of JSON with one key,
//! its name. Unknown fields are ignored, unknown messages do not parse and are skipped by the reader.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, env, io::{self, BufRead, Write}, os::unix::net::UnixStream, path::PathBuf};

pub const VERSION: u32 = 1;
/// What this version of the shell can show, for `opened`
pub const FEATURES: [&str; 33] = [
    "list", "grid", "tiles", "prompt", "secret", "multi", "search", "query", "hint", "body",
    "other-when", "set", "section", "pictures", "wide", "value", "states", "note", "buttons",
    "level", "parts", "scan", "slider", "progress", "colors",
    "follow", "chart", "marks", "before", "shortcut",
    "preview", "steps", "markdown",
];
/// A longer line ends the connection
pub const MAX_LINE: usize = 1 << 20;

macro_rules! message { ($($(#[$meta:meta])* $name:ident { $($(#[$field:meta])* $key:ident: $type:ty),* $(,)? })*) => { $(
    $(#[$meta])*
    #[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
    #[serde(default)]
    #[cfg_attr(feature = "strict", serde(deny_unknown_fields))]
    pub struct $name { $($(#[$field])* #[serde(skip_serializing_if = "is_default")] pub $key: $type),* }
)* } }
macro_rules! word { ($($(#[$meta:meta])* $name:ident { $first:ident $(, $rest:ident)* })*) => { $(
    $(#[$meta])*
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
    Layout { List, Grid, Tiles, Buttons, Text, Prompt }
    Input { Filter, Query, Text, Secret, None }
    Sort { Match, None }
    Accent { Primary, Secondary, Tertiary, Off }
    /// Of a row, several at once: a connected device can also be busy
    State { Other, Active, Urgent, Disabled, Busy, Quiet, Pinned, Shortcut }
    Search { All, Title }
    Width { Normal, Wide }
    /// When the typed text can be picked: if no row matches, always, or first of all if it is a number
    When { Nomatch, Always, Number }
    Size { Auto, Small, Large }
    /// What happened to a span of text in a diff
    Mark { None, Added, Removed }
    /// A ring around the icon, or the waves of a radio in its place
    Form { Ring, Signal }
    /// What is between two parts of a body: nothing, no connection, one that is made, one that is there, one that did not work
    Link { None, Open, Busy, Done, Failed }
    /// The state of a step in a pipeline or an entry in a preview
    Progress { Waiting, Running, Done, Failed, Warning, Skipped, Manual }
    Reason { Error, Picked, Cancelled, Replaced, Locked, Unsupported }
}

message! {
    Action { id: String, label: String, key: Option<String>, confirm: Option<String>, danger: bool }
    /// For text that is no row
    Other { id: String, label: String, when: When, icon: Option<Icon>, confirm: Option<String>, danger: bool }
    /// A block to read, above the rows.
    /// `marks` are parts of the text that were added or removed, `before` has another `text` with its
    /// `caption` on the left of this one to compare both, and `chart` draws a line over time below the text.
    /// With `markdown`, `text` is rendered with the shared editorial Markdown renderer; `images` is the explicit
    /// allowlist of local image files referenced by Markdown image destinations.
    Body {
        caption: Option<String>, text: Option<String>, detail: Option<String>, icon: Option<Icon>, state: State, size: Size, mono: bool,
        markdown: bool,
        find: Vec<String>,
        images: BTreeMap<String, PathBuf>,
        parts: Vec<Part>,
        /// From 0 to 1, or less than 0 if nobody knows how much there is
        progress: Option<f64>,
        chart: Option<Chart>,
        marks: Vec<Marked>,
        before: Option<Box<Body>>,
    }
    /// One stage of a pipeline, shown as a small shape on a row
    Step { state: Progress, label: Option<String> }
    /// A short piece of metadata shown as a chip at the top of a preview
    Fact { icon: Option<Icon>, label: Option<String>, value: String }
    /// A line with a state in a preview, such as a job of a pipeline
    Entry { title: String, state: Progress, hint: Option<String>, /** Seconds since 1970 while it is running */ since: Option<f64>, section: Option<String> }
    /// What is shown beside the list for the selected row.
    /// `images` is the explicit allowlist of local image paths that Markdown may display.
    Preview {
        id: String,
        caption: Option<String>,
        title: Option<String>,
        facts: Vec<Fact>,
        image: Option<PathBuf>,
        entries: Vec<Entry>,
        text: Option<String>,
        markdown: bool,
        mono: bool,
        find: Vec<String>,
        images: BTreeMap<String, PathBuf>,
    }
    /// From one byte of the text up to another
    Marked { from: usize, to: usize, mark: Mark }
    /// A line over time, values from 0 to 1. `now` is where the present is on it, from 0 to 1, and what comes after is expected
    Chart { line: Vec<f64>, now: f64, marks: Vec<ChartMark> }
    /// A place on a chart, from 0 to 1. `strong` is emphasized and stays where others make room
    ChartMark { at: f64, text: String, strong: bool }
    /// One of a few things next to each other, with how it is connected to the one before
    Part { icon: Option<Icon>, title: Option<String>, text: Option<String>, state: State, link: Link }
    Icon {
        name: Option<String>, app: Option<String>, path: Option<PathBuf>, text: Option<String>, color: Option<String>,
        /// Of what it stands for, such as a scene of lights
        colors: Vec<String>,
        level: Option<Level>,
    }
    /// How much there is of something, from 0 to 1, such as the charge of a battery. `low` if somebody should do something about it
    Level { value: f64, form: Form, low: bool }
    /// A value that the user can move. `max` and `step` are 100 and 5 if they are not set, and `least` is what the shell
    /// says instead of the smallest value
    Slider { value: f64, min: f64, max: f64, step: f64, unit: Option<String>, least: Option<String>, /** What it is, beside its keys */ label: Option<String> }
    View {
        id: String, parent: Option<String>, layout: Layout, columns: u8, lines: u8, width: Width, accent: Accent,
        input: Input, search: Search, sort: Sort, multi: bool, select: Option<String>, busy: bool,
        /// It listens for what is around, so there may be more rows soon
        scan: bool,
        /// The back end wants to hear which row is selected
        follow: bool,
        /// Shows a preview pane beside the list and implies `follow` (throttled while a key is held)
        preview: bool,
        /// Replaces what is typed, `""` too. Without it the text stays
        query: Option<String>,
        title: Option<String>, text: Option<String>, body: Option<Body>, placeholder: Option<String>, hint: Option<String>, other: Option<Other>, status: Option<String>, empty: Option<String>,
        icon: Option<Icon>, actions: Vec<Action>,
    }
    Row {
        id: String, title: String, subtitle: Option<String>, hint: Option<String>, value: Option<String>, keywords: Option<String>,
        icon: Option<Icon>, image: Option<PathBuf>, state: Vec<State>, section: Option<String>, actions: Vec<Action>, weight: f64,
        /// At the end of the row
        level: Option<Level>,
        slider: Option<Slider>,
        /// From 0 to 1, or less than 0 if nobody knows how much there is
        progress: Option<f64>,
        steps: Vec<Step>,
    }
    /// Only what changes. An empty string or list removes something
    Update {
        id: String, title: Option<String>, subtitle: Option<String>, hint: Option<String>, value: Option<String>,
        icon: Option<Icon>, image: Option<PathBuf>, state: Option<Vec<State>>, actions: Option<Vec<Action>>,
        level: Option<Level>, slider: Option<Slider>, progress: Option<f64>, steps: Option<Vec<Step>>,
    }
    Menu { v: u32, name: String, args: Vec<String>, env: BTreeMap<String, String>, cwd: Option<PathBuf>, pid: Option<u32> }
    Open { v: u32, view: Option<View> }
    Opened { v: u32, features: Vec<String> }
    Closed { reason: Reason }
    Failure { text: String }
    Note { text: String }
    Empty {}
    Pick { view: String, id: String, ids: Vec<String>, action: String, query: String }
    Text { view: String, text: String }
    /// The user moves a slider. `done` is the value where it stays for now
    Slide { view: String, id: String, value: f64, done: bool }
    /// Which row is selected, on a page with `follow` or `preview`
    Select { view: String, id: String }
    Back { view: String }
    Refresh { item: String }
    Dnd { by: String, on: bool }
    States { locked: Option<bool>, dnd: Option<bool>, menu: Option<String>, theme: Option<String> }
}

/// The first line of a connection. After `open`, the client is the back end of its own window
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
// There is one of them for each connection, and never a list
#[allow(clippy::large_enum_variant)]
pub enum Request { Menu(Menu), Open(Open), Get(Empty), Watch(Empty), Refresh(Refresh), Dnd(Dnd), Lock(Empty), Stats(Empty), Close(Empty) }

/// From a back end
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ToShell { View(Box<View>), Row(Row), Rows(Vec<Row>), Set(Vec<Row>), Update(Update), Remove(Vec<String>), Clear(Empty), Done(Empty), Error(Failure), Note(Note), Preview(Box<Preview>), Close(Empty) }

/// To a back end or a client
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum FromShell { Opened(Opened), Closed(Closed), Pick(Pick), Query(Text), Select(Select), Slide(Slide), Submit(Text), Back(Back), Ok(Empty), States(States), Stats(Failure), Error(Failure) }

impl Icon {
    pub fn name(name: &str) -> Option<Self> { Some(Self { name: Some(name.into()), ..Default::default() }) }
}
impl Level {
    /// Of a battery, in percent
    pub fn battery(percent: u8) -> Self { Self { value: f64::from(percent.min(100)) / 100.0, form: Form::Ring, low: percent <= 20 } }
    /// Of a radio, from 0 to 1
    pub fn signal(value: f64) -> Self { Self { value, form: Form::Signal, low: false } }
}
impl Slider {
    /// In percent, from 0 to 100
    pub fn percent(value: f64) -> Self { Self { value, unit: Some("%".into()), ..Default::default() } }
    pub fn max(&self) -> f64 { if self.max > self.min { self.max } else { self.min + 100.0 } }
    pub fn step(&self) -> f64 { if self.step > 0.0 { self.step } else { (self.max() - self.min) / 20.0 } }
    /// From 0 to 1
    pub fn part(&self) -> f64 { ((self.value - self.min) / (self.max() - self.min)).clamp(0.0, 1.0) }
    /// The value at a place from 0 to 1, without parts that nobody can see
    pub fn whole(&self, part: f64) -> f64 {
        let (all, value) = (self.max() - self.min, self.min + part * (self.max() - self.min));
        let fine = if all >= 50.0 { 1.0 } else { all / 100.0 };
        ((value / fine).round() * fine).clamp(self.min, self.max())
    }
    /// The next value of the grid that its steps make, in this direction
    pub fn next(&self, up: bool) -> f64 {
        let (step, at) = (self.step(), (self.value - self.min) / self.step());
        let to = if up { (at + 0.01).floor() + 1.0 } else { (at - 0.01).ceil() - 1.0 };
        (self.min + to * step).clamp(self.min, self.max())
    }
    pub fn text(&self) -> String {
        if let Some(least) = self.least.as_ref().filter(|_| self.value <= self.min) { return least.clone() }
        format!("{}{}", (self.value * 10.0).round() / 10.0, self.unit.as_deref().unwrap_or_default())
    }
}
impl Action {
    pub fn new(id: &str, label: &str) -> Self { Self { id: id.into(), label: label.into(), ..Default::default() } }
}
impl Other {
    pub fn new(id: &str, label: &str, when: When) -> Self { Self { id: id.into(), label: label.into(), when, ..Default::default() } }
}
impl Row {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self { Self { id: id.into(), title: title.into(), ..Default::default() } }
    pub fn apply(&mut self, new: Update) {
        let text = |old: &mut Option<String>, new: Option<String>| if let Some(new) = new { *old = Some(new).filter(|t| !t.is_empty()) };
        if let Some(title) = new.title { self.title = title }
        text(&mut self.subtitle, new.subtitle);
        text(&mut self.hint, new.hint);
        text(&mut self.value, new.value);
        if new.icon.is_some() { self.icon = new.icon }
        if new.image.is_some() { self.image = new.image }
        if let Some(state) = new.state { self.state = state }
        if let Some(actions) = new.actions { self.actions = actions }
        if new.level.is_some() { self.level = new.level }
        if new.slider.is_some() { self.slider = new.slider }
        if new.progress.is_some() { self.progress = new.progress }
        if let Some(steps) = new.steps { self.steps = steps }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_steps_and_formatting() {
        let s = Slider { least: Some("Off".into()), ..Slider::percent(62.0) };
        assert_eq!((s.next(true), s.next(false)), (65.0, 60.0));
        assert_eq!(s.text(), "62%");
        assert_eq!(Slider { value: 0.0, ..s.clone() }.text(), "Off");
        assert_eq!(s.whole(0.5), 50.0);
        assert!(Level::battery(20).low);
        assert!(!Level::battery(21).low);
    }
}
