//! The window of all menus. It exists once and shows what the current session sends.
use crate::{blob::{Blob, Shape}, body::{Body as Block, cut}, canvas::{Canvas, EDGE}, cell::{AROUND, BUTTON, Cell as RowCell, HEIGHT, INSIDE, Images, Kind, Look, glyph}, pane::Pane, server::{self, Given}, spring::*, stage::{Rect, Stage}};
use async_channel::Sender;
use gtk4::{gdk, gio, glib, graphene, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer as Shell, LayerShell};
use protocol::*;
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, rc::Rc, time::Duration};

const SEARCH: i32 = 88;
/// With a hint in it
const SEARCH_HINT: i32 = 104;
const PAD: f64 = 12.0;
const GAP: f64 = 4.0;
const ROW: f64 = 72.0;
/// For rows with several lines of text
const WIDE: i32 = 860;
/// With pictures
const WIDEST: i32 = 1106;
/// Opacity of the first frame
const VISIBLE: f64 = 0.4;
/// Rows that are visible at once
const ROWS: f64 = 7.0;
/// A cell of a grid
const CELL: f64 = 76.0;
const TILE: f64 = 178.0;
const CARD: f64 = 124.0;
/// The title below the picture of a tile, with the space around both
const CAPTION: f64 = 44.0;
/// Around all pictures, and between two of them or two buttons
const FRAME: f64 = 20.0;
const WIDE_GAP: f64 = 8.0;
/// The window with two answers, and the field above pictures
const NARROW: i32 = 640;
const ANSWER: f64 = 148.0;
/// The heading of a section, and what is between two of them
const HEAD: f64 = 32.0;
const APART: f64 = 8.0;
/// Keys of the selected row
const FOOTER: i32 = 36;
/// The list beside a preview. The preview gets the rest, and is left out where that is less than this
const LIST: f64 = 440.0;
const LEAST: f64 = 360.0;
/// Between two rows that a back end hears of while a key is held, and fallback wait before first preview
const PEEK: i64 = 90_000;
const FIRST_PEEK: Duration = Duration::from_millis(220);
const NOTE: Duration = Duration::from_millis(2500);
/// Lines and characters of an error, which can be all that a program has said
const NOTE_MOST: (usize, usize) = (12, 1200);
/// The row with the text that was typed. No other one can have this name, as JSON has it as an escape at most
const OTHER: &str = "\u{0}other";
/// Corners of a row that are also corners of its block
const CORNERS: [(&str, u8); 4] = [("tl", 1), ("tr", 2), ("bl", 4), ("br", 8)];
/// While a slider moves, its back end hears of it this often, and how long after the last key it is where it stays
const SLIDES: Duration = Duration::from_millis(50);
const RESTS: Duration = Duration::from_millis(250);
/// How long the shell knows better than the back end where a slider is, whose rows can be from before
const OWNS: Duration = Duration::from_millis(1000);
/// How far the pointer moves on a card before that is no click any more
const DRAG: f64 = 8.0;
/// How long the selection stays where it was after typing, for the rows of a back end that searches itself. Some only
/// want to know the text, and others can be slow
const LATE: Duration = Duration::from_millis(250);
/// How long a window or a new page waits for its first rows
const PATIENCE: Duration = Duration::from_millis(40);

struct Item { row: Row, title: String, more: String, height: f64, measured: bool, version: u64 }

#[derive(Default)]
struct Session { id: u64, name: String, given: Given, to: Option<Sender<FromShell>>, done: bool }

#[derive(Default)]
struct Saved { query: String, id: Option<String> }

/// The slider that was moved last
struct Slid { id: String, value: f64, told: Option<(f64, bool)>, theirs: Option<Slider>, timer: Option<glib::SourceId>, rests: Option<glib::SourceId> }

/// The pointer on a slider, from the press until the next one
struct Grab { id: String, from: Option<(f64, f64)>, moved: bool, down: bool }

struct Motion { fade: Spring, height: Spring, scroll: Spring, /** How much is seen of the waves of a scan */ waves: Spring, last: i64, ticking: bool }

struct Model {
    session: Session,
    view: View,
    items: Vec<Item>,
    index: HashMap<String, usize>,
    shown: Vec<usize>,
    places: Vec<Rect>,
    corners: Vec<u8>,
    heads: Vec<(String, Rect)>,
    /// The sections have headings
    sections: bool,
    /// The tiles are pictures
    pictures: bool,
    /// The typed text is a row
    offered: bool,
    /// Some row that is shown has an action with a key
    keyed: bool,
    cells: HashMap<String, RowCell>,
    spare: Vec<RowCell>,
    selected: Option<String>,
    /// The user has moved the selection, so new rows do not
    moved: bool,
    /// With keys, and nothing was typed since
    stepped: bool,
    /// To select as soon as it is there
    want: Option<String>,
    /// The rows are those for an older text, until the back end has searched or this one is over. The selection moves
    /// together with the rows, or it would be on the first of the old ones for some frames
    stale: Option<glib::SourceId>,
    /// Where the selected row was that is gone
    near: Option<usize>,
    /// The rows are other ones than before, as after typing. Nothing fades or slides until the selection is moved:
    /// the widgets are used again, so the old selection would fade out somewhere further down
    still: bool,
    /// Scrolled with the wheel, away from the selected row
    wheel: bool,
    /// Drawn once at the start, invisible, so everything is loaded
    quiet: bool,
    width: f64,
    /// Of the monitor, and what is left of its height for rows
    monitor: (i32, i32),
    room: f64,
    marked: HashSet<String>,
    pages: HashMap<String, Saved>,
    /// What is still there is from another session
    fresh: bool,
    confirm: Option<(String, Action)>,
    /// The view and the row that the back end has heard of last, if it follows the selection
    told: Option<(String, String)>,
    peeked_at: i64,
    peek: Option<glib::SourceId>,
    /// The page that the menu has opened with, before the user did anything. There Esc closes the window
    entry: String,
    acted: bool,
    /// The page whose back end was told to go back. If it does not, Esc closes the window as well
    left: Option<String>,
    error: Option<String>,
    note: Option<(String, glib::SourceId)>,
    motion: Motion,
    open: bool,
    /// Nothing is drawn until there are rows or this one is over
    hold: Option<glib::SourceId>,
    query_sent: Option<glib::SourceId>,
    changing: bool,
    version: u64,
    turn: f64,
    /// Of the rows that are busy
    spin: f64,
    /// Of the waves of a scan
    wave: f64,
    /// Rows that came while the others were there. They fade in
    arrived: HashSet<String>,
    typed: i64,
    pointer: Option<(f64, f64)>,
    slid: Option<Slid>,
    grab: Option<Grab>,
    /// This frame is for a slider below the pointer
    held: bool,
    asked: i64,
    frames: Vec<(i64, gdk::FrameTimings)>,
}

pub struct Picker {
    window: gtk4::Window,
    canvas: Canvas,
    content: gtk4::Box,
    search: gtk4::Box,
    icon: gtk4::Overlay,
    cookie: Blob,
    sign: gtk4::Label,
    portrait: gtk4::Image,
    text: gtk4::Text,
    hint: gtk4::Label,
    status: gtk4::Label,
    note: gtk4::Label,
    panel: gtk4::Box,
    body: Block,
    stage: Stage,
    pane: Rc<Pane>,
    heads: RefCell<Vec<gtk4::Label>>,
    footer: gtk4::Box,
    chips: Vec<Chip>,
    /// The keys that move a slider
    moves: Chip,
    ruler: gtk4::Label,
    images: Images,
    /// The key that is down, by its place on the keyboard
    held: Cell<Option<u32>>,
    model: RefCell<Model>,
}

/// An action and its key
struct Chip { root: gtk4::Box, label: gtk4::Label, key: gtk4::Label }

/// `alt+x` as people write it
fn key_name(key: &str) -> String {
    let word = |part: &str| match part {
        "return" => "Enter".into(),
        part => part.chars().next().map(|c| c.to_uppercase().chain(part.chars().skip(1)).collect()).unwrap_or_default(),
    };
    key.split('+').map(word).collect::<Vec<String>>().join("+")
}

/// `10`, `-3`, `2.5` or `45 %`
fn number(text: &str) -> bool {
    let text = text.trim();
    let text = text.strip_suffix('%').unwrap_or(text).trim_end();
    let text = text.strip_prefix(['+', '-']).unwrap_or(text);
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    match text.split_once(['.', ',']) { Some((whole, part)) => digits(whole) && digits(part), None => digits(text) }
}

/// Every word has to be somewhere. Start of the title, start of a word, inside of it, the rest.
/// For a row that is used, the start of a word is as good as that of the title, so only the use decides between those.
/// `full`, the whole title, is always the best match
/// `loose`: letters that are only somewhere in the title, in their order, are a match as well
fn score(item: &Item, words: &[&str], full: Option<&str>, loose: bool) -> Option<i32> {
    if full == Some(&item.title) { return Some(i32::MAX) }
    let weight = item.row.weight.clamp(0.0, 1.0);
    words.iter().map(|word| Some(match item.title.find(word) {
        Some(0) => 1000,
        Some(at) if !item.title[..at].ends_with(char::is_alphanumeric) => 700 + (300.0 * (weight * 4.0).min(1.0)) as i32,
        Some(_) => 400,
        None if item.more.contains(word) => 200,
        None if loose && words.len() == 1 => {
            let mut left = word.chars().peekable();
            for c in item.title.chars() { left.next_if_eq(&c); }
            left.peek().is_none().then_some(0)?
        }
        None => return None,
    })).sum::<Option<i32>>().map(|s| {
        // Letters that are only somewhere in the title are hardly a match. The length decides between rows that are used as little
        let most = if s == 0 { 100.0 } else { 500.0 };
        s + (most * weight) as i32 - (item.title.len().min(150) as f64 * (1.0 - weight)) as i32
    })
}

impl Picker {
    pub fn new(app: &gtk4::Application) -> Rc<Self> {
        let text = gtk4::Text::builder().hexpand(true).build();
        let cookie = Blob::new(Shape { lobes: 9, size: 64.0, depth: 0.06, turn: 0.0 });
        cookie.set_size_request(64, 64);
        let icon = gtk4::Overlay::builder().child(&cookie).valign(gtk4::Align::Center).build();
        let sign = gtk4::Label::new(None);
        icon.add_overlay(&sign);
        let portrait = gtk4::Image::builder().visible(false).build();
        icon.add_overlay(&portrait);
        icon.set_measure_overlay(&portrait, true);
        // Labels fill the width that there is. With `max_width_chars` a long text does not ask for more, or the window would become wider
        let hint = gtk4::Label::builder().css_classes(["about-text"]).xalign(0.0).max_width_chars(1).ellipsize(gtk4::pango::EllipsizeMode::End).visible(false).build();
        let texts = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).valign(gtk4::Align::Center).hexpand(true).build();
        texts.append(&text);
        texts.append(&hint);
        let status = gtk4::Label::builder().css_classes(["status"]).valign(gtk4::Align::Center).max_width_chars(32).ellipsize(gtk4::pango::EllipsizeMode::End).build();
        let search = gtk4::Box::builder().css_classes(["search"]).spacing(20).height_request(SEARCH).overflow(gtk4::Overflow::Hidden).build();
        for w in [icon.upcast_ref::<gtk4::Widget>(), texts.upcast_ref(), status.upcast_ref()] { search.append(w) }
        let note = gtk4::Label::builder().css_classes(["note"]).wrap(true).wrap_mode(gtk4::pango::WrapMode::WordChar).max_width_chars(1).xalign(0.0).visible(false).build();
        let stage = Stage::new();
        let ruler = gtk4::Label::builder().css_classes(["title", "long"]).wrap(true).wrap_mode(gtk4::pango::WrapMode::WordChar)
            .ellipsize(gtk4::pango::EllipsizeMode::End).build();
        stage.add(&ruler);
        ruler.set_child_visible(false);
        let images = Images::default();
        let pane = Pane::new(images.clone());
        let both = gtk4::Box::builder().spacing(PAD as i32).build();
        both.append(&stage);
        both.append(&pane.root);
        let panel = gtk4::Box::builder().css_classes(["panel"]).orientation(gtk4::Orientation::Vertical).build();
        let body = Block::new(images.clone());
        let footer = gtk4::Box::builder().css_classes(["footer"]).spacing(8).halign(gtk4::Align::End).height_request(FOOTER).visible(false).build();
        let mut chips: Vec<Chip> = (0..6).map(|_| {
            let chip = Chip { root: gtk4::Box::builder().css_classes(["chip"]).spacing(6).valign(gtk4::Align::Center).build(), label: gtk4::Label::builder().max_width_chars(24).ellipsize(gtk4::pango::EllipsizeMode::End).build(), key: gtk4::Label::builder().css_classes(["key"]).build() };
            chip.root.append(&chip.label);
            chip.root.append(&chip.key);
            footer.append(&chip.root);
            chip
        }).collect();
        let moves = chips.remove(0);
        for w in [note.upcast_ref::<gtk4::Widget>(), body.root.upcast_ref(), both.upcast_ref(), footer.upcast_ref()] { panel.append(w) }
        let content = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(PAD as i32).build();
        content.append(&search);
        content.append(&panel);
        // A grid with all of its rows is in the middle, a little above it
        let canvas = Canvas::new(&content, SEARCH + 4 * PAD as i32 + (ROWS * (CELL + GAP)) as i32 + 40);
        let window = gtk4::Window::builder().application(app).css_classes(["picker"]).child(&canvas).build();
        window.init_layer_shell();
        window.set_namespace(Some("wayland-shell-picker"));
        window.set_layer(Shell::Overlay);
        window.set_exclusive_zone(-1);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] { window.set_anchor(edge, true) }

        let still = |kind| Spring::new(0.0, kind);
        let model = Model {
            session: Session { done: true, ..Default::default() }, view: View::default(), items: vec![], index: HashMap::new(), shown: vec![], places: vec![], corners: vec![], heads: vec![], sections: false, pictures: false, offered: false, keyed: false, cells: HashMap::new(), spare: vec![],
            selected: None, moved: false, stepped: false, want: None, stale: None, near: None, still: true, wheel: false, quiet: false, width: 0.0, monitor: canvas.size(), room: f64::MAX, marked: HashSet::new(), pages: HashMap::new(), fresh: true, confirm: None, told: None, peeked_at: 0, peek: None, entry: String::new(), acted: false, left: None, error: None, note: None,
            motion: Motion { fade: still(EFFECTS), height: still(motion().default), scroll: still(SCROLL), waves: still(motion().default), last: 0, ticking: false },
            open: false, hold: None, query_sent: None, changing: false, version: 0, turn: 0.0, spin: 0.0, wave: 0.0, arrived: HashSet::new(), typed: 0, pointer: None, slid: None, grab: None, held: false, asked: 0, frames: vec![],
        };
        let picker = Rc::new(Self { window, canvas, content, search, icon, cookie, sign, portrait, text, hint, status, note, panel, body, stage, pane, heads: RefCell::default(), footer, chips, moves, ruler, images, held: Cell::default(), model: RefCell::new(model) });
        picker.connect();
        if !animated() { picker.window.add_css_class("still") }
        // Styles, fonts and the first widgets are loaded now and not when it opens
        gtk4::prelude::WidgetExt::realize(&picker.window);
        let warm: Vec<RowCell> = (0..10).map(|_| RowCell::new(Kind::Row)).collect();
        for cell in &warm { cell.root.set_visible(false); picker.stage.add(&cell.root) }
        picker.model.borrow_mut().spare = warm;
        picker
    }

    pub fn pango(&self) -> gtk4::pango::Context { self.window.pango_context() }

    fn connect(self: &Rc<Self>) {
        let this = self;
        this.text.connect_changed(glib::clone!(#[weak] this, move |_| this.typed()));
        let pointer = gtk4::EventControllerMotion::new();
        // Only a pointer that really moves selects, not one that rests where the window opens
        pointer.connect_motion(glib::clone!(#[weak] this, move |_, x, y| {
            let moved = this.model.borrow_mut().pointer.replace((x, y)).is_some_and(|last| last != (x, y));
            if moved && !this.model.borrow().grab.as_ref().is_some_and(|g| g.down) && let Some(at) = this.at(x, y) { this.select(at, None) }
        }));
        this.content.add_controller(pointer);
        let click = gtk4::GestureClick::new();
        click.connect_released(glib::clone!(#[weak] this, move |_, _, x, y| {
            if this.model.borrow().grab.as_ref().is_some_and(|g| g.moved) { return }
            if let Some(at) = this.at(x, y) { this.select(at, None); this.act(0) }
        }));
        this.content.add_controller(click);
        let drag = gtk4::GestureDrag::new();
        drag.connect_drag_begin(glib::clone!(#[weak] this, move |_, x, y| this.grab(x, y)));
        drag.connect_drag_update(glib::clone!(#[weak] this, move |drag, dx, dy| if let Some((x, y)) = drag.start_point() { this.drag(x + dx, y + dy, dx) }));
        drag.connect_drag_end(glib::clone!(#[weak] this, move |_, _, _| this.let_go()));
        this.content.add_controller(drag);
        let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        wheel.connect_scroll(glib::clone!(#[weak] this, #[upgrade_or] glib::Propagation::Proceed, move |wheel, _, dy| {
            let over = { let m = this.model.borrow(); m.pointer.filter(|_| m.end() == 0.0) }.and_then(|(x, y)| this.at(x, y));
            if let Some(at) = over && dy != 0.0 && this.model.borrow().slider(at).is_some() { this.select(at, None); this.nudge(dy < 0.0); return glib::Propagation::Stop }
            let step = if wheel.unit() == gdk::ScrollUnit::Wheel { let m = this.model.borrow(); m.row() + m.gap() } else { 1.0 };
            { let mut m = this.model.borrow_mut(); let end = m.end(); m.wheel = true; m.motion.scroll.target = (m.motion.scroll.target + dy * step).clamp(0.0, end); }
            this.moving();
            glib::Propagation::Stop
        }));
        this.panel.add_controller(wheel);
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(#[weak] this, #[upgrade_or] glib::Propagation::Proceed, move |_, key, code, state| {
            let again = this.held.replace(Some(code)) == Some(code);
            if this.key(key, state, again) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        }));
        keys.connect_key_released(glib::clone!(#[weak] this, move |_, _, code, _| if this.held.get() == Some(code) { this.held.set(None) }));
        this.window.add_controller(keys);
        // Less room on another monitor
        this.canvas.connect_resized(glib::clone!(#[weak] this, move || { glib::idle_add_local_once(glib::clone!(#[weak] this, move || if this.model.borrow().open { this.refresh() })); }));
        // An open menu keeps the keyboard, so it only loses it to something like a lock screen. What it shows and what its back
        // end does, such as pairing or a scan, is not for whoever stands in front of that
        this.window.connect_is_active_notify(glib::clone!(#[weak] this, move |window| {
            if window.is_active() || !this.model.borrow().open { return }
            let id = this.model.borrow().session.id;
            glib::spawn_future_local(async move {
                if gio::spawn_blocking(server::locked).await.ok().flatten() == Some(true) && this.model.borrow().session.id == id { this.close(Reason::Locked) }
            });
        }));
        this.window.connect_realize(glib::clone!(#[weak] this, move |window| {
            let clock = window.surface().expect("surface").frame_clock();
            clock.connect_after_paint(glib::clone!(#[weak] this, move |clock| {
                let Ok(mut m) = this.model.try_borrow_mut() else { return };
                let now = glib::monotonic_time();
                if m.asked == 0 || !m.open || now - m.asked > 800_000 { return }
                if let Some(timings) = clock.current_timings() { m.frames.push((now, timings)) }
                if m.frames.len() == 2 && m.view.preview {
                    let this = this.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(timer) = this.model.borrow_mut().peek.take() { timer.remove() }
                        this.tell_selected();
                    });
                }
            }));
        }));
    }

    // ---- What the session wants

    /// Returns whether the session is open now
    pub fn open(self: &Rc<Self>, id: u64, name: String, given: Given, view: Option<View>, to: Sender<FromShell>, asked: i64) {
        // The same key again closes it. A menu that is asked for something else begins again
        let same = { let m = self.model.borrow(); m.open && !name.is_empty() && m.session.name == name && (given == Given::default() || given == m.session.given) };
        if same {
            self.close(Reason::Cancelled);
            let _ = to.try_send(FromShell::Closed(Closed { reason: Reason::Replaced }));
            return;
        }
        self.finish(Reason::Replaced);
        self.loud();
        // The end of a key press that has closed the window went to another one
        if !self.model.borrow().open { self.held.set(None) }
        {
            let mut m = self.model.borrow_mut();
            m.session = Session { id, name: name.clone(), given, to: Some(to.clone()), done: false };
            m.pages.clear();
            m.fresh = true;
            (m.told, m.peeked_at) = (None, 0);
            if let Some(timer) = m.peek.take() { timer.remove() }
            (m.acted, m.left) = (false, None);
            m.frames.clear();
            m.asked = asked;
            m.pointer = None;
            m.forget_slide();
            m.error = None;
            if let Some((_, timer)) = m.note.take() { timer.remove() }
        }
        let _ = to.try_send(FromShell::Opened(Opened { v: VERSION, features: FEATURES.map(String::from).to_vec() }));
        self.page(view.unwrap_or_default(), true);
        server::menu_is(Some(&name));
    }

    /// Shows these rows once, almost transparent and without input. Fonts, icons and shaders are loaded then
    pub fn warm(self: &Rc<Self>, rows: Vec<Row>) {
        { let mut m = self.model.borrow_mut(); if m.open || !m.session.done { return } m.session = Session { id: u64::MAX, ..Default::default() }; m.quiet = true; }
        self.page(View { id: "warm".into(), actions: vec![Action { key: Some("alt+x".into()), ..Action::new("warm", "Warm") }], ..Default::default() }, true);
        self.rows(rows);
        let (this, frames) = (self, std::cell::Cell::new(0));
        self.window.add_tick_callback(glib::clone!(#[weak] this, #[upgrade_or] glib::ControlFlow::Break, move |window, _| {
            window.queue_draw();
            if frames.replace(frames.get() + 1) < 8 { return glib::ControlFlow::Continue }
            if this.model.borrow().quiet {
                { let mut m = this.model.borrow_mut(); (m.session.done, m.open) = (true, false); m.motion.fade.jump(0.0); }
                this.moving();
                this.loud();
            }
            glib::ControlFlow::Break
        }));
    }
    fn loud(&self) {
        if !std::mem::replace(&mut self.model.borrow_mut().quiet, false) { return }
        self.model.borrow_mut().open = false;
        self.canvas.set_quiet(false);
    }

    pub fn message(self: &Rc<Self>, id: u64, message: ToShell) {
        { let m = self.model.borrow(); if m.session.id != id || m.session.done { return } }
        match message {
            ToShell::View(view) => { let new = self.model.borrow().view.id != view.id; self.page(*view, new) }
            ToShell::Row(row) => self.rows(vec![row]),
            ToShell::Rows(rows) => self.rows(rows),
            ToShell::Update(new) => {
                { let mut m = self.model.borrow_mut(); if let Some(&i) = m.index.get(&new.id) { let mut row = m.items[i].row.clone(); row.apply(new); m.put(row) } }
                self.refresh();
            }
            ToShell::Remove(ids) => {
                { let mut m = self.model.borrow_mut(); let next = m.neighbour(&ids); m.items.retain(|i| !ids.contains(&i.row.id)); m.reindex(); if next.is_some() { m.selected = next } }
                self.refresh();
            }
            ToShell::Set(rows) => { self.model.borrow_mut().set(rows); self.ready(); self.model.borrow_mut().arrived.clear() }
            ToShell::Clear(_) => self.model.borrow_mut().empty(),
            ToShell::Done(_) => { { let mut m = self.model.borrow_mut(); (m.view.busy, m.view.scan) = (false, false); } self.ready() }
            // An empty one only takes the last one away
            ToShell::Error(error) if error.text.is_empty() => { self.model.borrow_mut().error = None; self.refresh() }
            ToShell::Error(error) => { self.forget_note(); self.model.borrow_mut().give_back(); { let mut m = self.model.borrow_mut(); m.error = Some(error.text); (m.view.busy, m.view.scan) = (false, false); } self.ready() }
            ToShell::Note(note) => self.tell_user(note.text),
            // One for a row that is not selected any more came too late
            ToShell::Preview(preview) => {
                let here = { let m = self.model.borrow(); m.view.preview && m.selected.as_ref() == Some(&preview.id) };
                if here { self.pane.show(*preview) }
            }
            ToShell::Close(_) => self.close(Reason::Picked),
        }
    }

    pub fn ended(self: &Rc<Self>, id: u64, error: Option<String>) {
        if self.model.borrow().session.id != id { return }
        match error { Some(text) => self.message(id, ToShell::Error(Failure { text })), None => self.close(Reason::Cancelled) }
    }

    /// Says that something worked, for a moment
    fn tell_user(self: &Rc<Self>, text: String) {
        self.forget_note();
        let this = self;
        let timer = glib::timeout_add_local_once(NOTE, glib::clone!(#[weak] this, move || { this.model.borrow_mut().note = None; this.refresh() }));
        { let mut m = self.model.borrow_mut(); m.error = None; m.note = Some((text, timer)); }
        self.ready();
    }
    /// Returns whether there was one
    fn forget_note(&self) -> bool { let note = self.model.borrow_mut().note.take(); note.map(|(_, timer)| timer.remove()).is_some() }

    fn page(self: &Rc<Self>, mut view: View, new: bool) {
        let mut query = view.query.take();
        let given = query.is_some();
        if new {
            self.forget_note();
            self.tell_slide(true);
            let saved = {
                let mut m = self.model.borrow_mut();
                m.catch_up();
                m.forget_slide();
                // Half of a password is not kept, or it would be there again on the next page with this name
                let typed = if m.view.input == Input::Secret { String::new() } else { self.text.text().into() };
                let old = Saved { query: typed, id: m.selected.take() };
                let left = m.view.id.clone();
                if !std::mem::take(&mut m.fresh) { m.pages.insert(left, old); }
                m.empty();
                m.left = None;
                if !m.acted { m.entry.clone_from(&view.id) }
                m.marked.clear();
                m.error = None;
                let saved = m.pages.remove(&view.id).unwrap_or_default();
                m.want = saved.id;
                (m.moved, m.stepped, m.told, m.peeked_at) = (false, false, None, 0);
                if let Some(timer) = m.peek.take() { timer.remove() }
                m.motion.scroll.jump(0.0);
                saved.query
            };
            query = query.or(Some(saved));
        }
        if let Some(query) = query.filter(|query| new || *query != self.text.text()) {
            {
                let mut m = self.model.borrow_mut();
                // Who has sent it knows it
                if let Some(timer) = m.query_sent.take() { timer.remove() }
                m.still = true;
                m.changing = true;
                if !new { m.moved = false; m.motion.scroll.target = 0.0 }
            }
            self.text.set_text(&query);
            self.text.set_position(-1);
            self.model.borrow_mut().changing = false;
        }
        if view.select.is_some() { self.model.borrow_mut().want.clone_from(&view.select) }
        let secret = view.input == Input::Secret;
        self.text.set_visibility(!secret);
        // Nothing to type there, so nothing is taken that would only be in the way of going back
        self.text.set_editable(view.input != Input::None);
        if view.input == Input::None { self.text.add_css_class("fixed") } else { self.text.remove_css_class("fixed") }
        self.text.set_input_purpose(if secret { gtk4::InputPurpose::Password } else { gtk4::InputPurpose::FreeForm });
        let rows = !matches!(view.layout, Layout::Prompt | Layout::Text);
        // It has not heard of what was typed while the page had another `input`, such as before the program was there
        let unheard = !new && !given && view.input == Input::Query && self.model.borrow().view.input != Input::Query && !self.text.text().is_empty();
        // A question stays while the page around it changes, such as the bytes of a transfer
        { let mut m = self.model.borrow_mut(); if new { m.confirm = None } m.view = view; m.version += 1; let v = m.version; for i in &mut m.items { (i.version, i.height, i.measured) = (v, 0.0, false) } }
        if unheard { self.send_query() }
        // Without waiting if it takes longer anyway. A plugin that is registered with a view sends that again before its
        // first rows, which is not yet what the window waits for
        let (busy, open, waits) = { let m = self.model.borrow(); (m.view.busy, m.open, m.hold.is_some()) };
        if !rows || busy && !open || !new && (busy || !waits) { return self.ready() }
        let mut m = self.model.borrow_mut();
        if m.hold.is_none() {
            let this = self;
            m.hold = Some(glib::timeout_add_local_once(PATIENCE, glib::clone!(#[weak] this, move || { this.model.borrow_mut().hold = None; this.ready() })));
        }
    }

    fn rows(self: &Rc<Self>, rows: Vec<Row>) {
        let some = !rows.is_empty();
        { let mut m = self.model.borrow_mut(); for row in rows { m.put(row) } }
        if some { self.ready() }
    }

    /// There is something to show
    fn ready(self: &Rc<Self>) {
        if let Some(hold) = self.model.borrow_mut().hold.take() { hold.remove() }
        self.refresh();
        let mut m = self.model.borrow_mut();
        if m.open || m.session.done { return }
        m.open = true;
        // Half of it is there from the start, only the rest unfolds
        let to = m.motion.height.target;
        m.motion.height.jump(to / 2.0);
        m.motion.height.target = to;
        let quiet = m.quiet;
        // GTK draws nothing at all while it is invisible, so the first frame would come two frames later
        if !quiet { let now = m.motion.fade.value.max(VISIBLE); m.motion.fade.jump(now) }
        m.motion.fade.target = if quiet { 0.005 } else { 1.0 };
        if quiet { let to = m.motion.height.target; m.motion.height.jump(to) }
        drop(m);
        self.window.set_keyboard_mode(if quiet { KeyboardMode::None } else { KeyboardMode::Exclusive });
        self.moving();
        self.window.present();
        self.tell_selected();
        if quiet { return self.canvas.set_quiet(true) }
        self.text.grab_focus();
        // Selects all text, which would be typed over
        self.text.set_position(-1);
    }

    // ---- What the user does

    fn tell(&self, message: FromShell) {
        // The last value comes before what is done next
        if !matches!(message, FromShell::Slide(_)) { self.tell_slide(true) }
        let m = self.model.borrow();
        if let (Some(to), false) = (&m.session.to, m.session.done) { let _ = to.try_send(message); }
    }

    /// For a page with `follow` or `preview`. Previews wait for the first two frames and throttle held keys
    fn tell_selected(self: &Rc<Self>) {
        let this = self;
        let (select, clear_pane) = {
            let mut m = self.model.borrow_mut();
            if (!m.view.follow && !m.view.preview) || !m.open || m.session.done { return }
            let preview = m.view.preview;
            if preview {
                if m.hold.is_some() || m.peek.is_some() { return }
                // The window comes first. A preview would be made before its first frame otherwise
                if m.frames.len() < 2 && glib::monotonic_time() - m.asked < 500_000 {
                    m.peek = Some(glib::timeout_add_local_once(FIRST_PEEK, glib::clone!(#[weak] this, move || {
                        this.model.borrow_mut().peek = None;
                        this.tell_selected();
                    })));
                    return;
                }
            }
            let id = m.selected.clone().filter(|_| !m.shown.is_empty()).filter(|id| id != OTHER && m.index.contains_key(id)).unwrap_or_default();
            let now = Some((m.view.id.clone(), id.clone()));
            if m.told == now { return }
            if preview {
                let wait = PEEK - (glib::monotonic_time() - m.peeked_at);
                if wait > 0 {
                    m.peek = Some(glib::timeout_add_local_once(Duration::from_micros(wait as u64), glib::clone!(#[weak] this, move || {
                        this.model.borrow_mut().peek = None;
                        this.tell_selected();
                    })));
                    return;
                }
                m.peeked_at = glib::monotonic_time();
            }
            m.told = now;
            let view = m.view.id.clone();
            if preview && id.is_empty() { (None, true) } else { (Some(Select { view, id }), false) }
        };
        if clear_pane { self.pane.clear() }
        if let Some(select) = select { self.tell(FromShell::Select(select)) }
    }

    fn typed(self: &Rc<Self>) {
        let this = self;
        {
            let mut m = self.model.borrow_mut();
            if m.changing { return }
            m.typed = glib::monotonic_time();
            m.confirm = None;
            m.still = true;
            m.stepped = false;
            if m.view.input == Input::Query && m.query_sent.is_none() {
                m.query_sent = Some(glib::timeout_add_local_once(Duration::from_millis(50), glib::clone!(#[weak] this, move || {
                    this.model.borrow_mut().query_sent = None;
                    this.send_query();
                })));
            }
            // Other text, so the best match again, on a page that the back end searches as well
            if m.view.input == Input::Filter {
                m.selected = None;
                // At once: far down in a long list there would be nothing on the way back but the space of rows that are gone
                let far = m.motion.scroll.value > m.tall();
                if far { m.motion.scroll.jump(0.0) } else { m.motion.scroll.target = 0.0 }
            }
            if matches!(m.view.input, Input::Filter | Input::Query) { m.moved = false; m.want = None }
            if m.view.input == Input::Query {
                m.catch_up();
                if m.position().is_some_and(|p| p > 0) { m.stale = Some(glib::timeout_add_local_once(LATE, glib::clone!(#[weak] this, move || { this.model.borrow_mut().stale = None; this.refresh() }))) }
            }
        }
        self.refresh();
    }
    /// What a key does is about the text that is there now, so it does not wait for the rows
    fn catch_up(self: &Rc<Self>) { let waited = self.model.borrow_mut().catch_up(); if waited { self.refresh() } }
    fn send_query(&self) {
        let view = self.model.borrow().view.id.clone();
        self.tell(FromShell::Query(Text { view, text: self.text.text().into() }));
    }

    /// `again`: nobody has pressed it, it is held and repeats
    fn key(self: &Rc<Self>, key: gdk::Key, state: gdk::ModifierType, again: bool) -> bool {
        use gdk::Key;
        let mods = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::SUPER_MASK);
        let ctrl = mods == gdk::ModifierType::CONTROL_MASK;
        let vi = ctrl || mods == gdk::ModifierType::ALT_MASK;
        let own = || self.model.borrow().actions().iter().position(|a| a.key.as_deref().is_some_and(|k| is_key(k, key, mods)));
        if own().is_some() { self.catch_up() }
        // On a row with a slider, sideways is its value. Where that is another column, with Shift
        let side = match key { Key::Right => Some((true, true)), Key::Left => Some((false, true)), Key::l | Key::L if vi_shift(mods) => Some((true, false)), Key::h | Key::H if vi_shift(mods) => Some((false, false)), _ => None };
        if let Some((up, arrow)) = side && self.model.borrow().slides() {
            let (one, moved) = { let m = self.model.borrow(); (m.columns() == 1, m.stepped) };
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            let ends = self.text.text().is_empty() || moved || up && self.text.position() >= self.text.text().chars().count() as i32;
            if shift || one && (!arrow || mods.is_empty() && ends) { self.nudge(up); return true }
        }
        let (columns, stepped, own) = { let m = self.model.borrow(); (m.columns() as i64, m.stepped, own()) };
        if self.forget_note() { self.refresh() }
        // One that is held would answer its own question, or act on the page that comes next
        if again && (own.is_some() || matches!(key, Key::Return | Key::KP_Enter)) { return true }
        if let Some(action) = own { self.act(action); return true }
        match key {
            Key::Escape => self.leave(again),
            Key::Return | Key::KP_Enter if ctrl && { let m = self.model.borrow(); m.offered && m.view.other.as_ref().is_some_and(|o| o.when == When::Always) } => self.run(0, true),
            Key::Return | Key::KP_Enter => self.enter(),
            Key::Down => self.step(columns),
            Key::Up => self.step(-columns),
            Key::j if vi => self.step(columns),
            Key::k if vi => self.step(-columns),
            Key::l if vi => self.step(1),
            Key::h if vi => self.step(-1),
            Key::n if ctrl => self.step(1),
            Key::p if ctrl => self.step(-1),
            Key::e if vi => self.leaf(true),
            Key::y if vi => self.leaf(false),
            Key::Page_Down => self.leaf(true),
            Key::Page_Up => self.leaf(false),
            // Not with Ctrl, which empties the field
            Key::d if mods == gdk::ModifierType::ALT_MASK && (self.pane.leaf(true) || self.body.leaf(true)) => {}
            Key::u if mods == gdk::ModifierType::ALT_MASK && (self.pane.leaf(false) || self.body.leaf(false)) => {}
            // The cursor in the text first, and the selection if it cannot go further or is what was moved last
            Key::Right if columns > 1 && (stepped || self.text.position() >= self.text.text().chars().count() as i32) => self.step(1),
            Key::Left if columns > 1 && (stepped || self.text.position() == 0) => self.step(-1),
            // What Shift makes of Tab. It marks nothing, so it also leads back to a row that was marked by mistake
            Key::ISO_Left_Tab => self.step(-1),
            Key::Tab if mods.contains(gdk::ModifierType::SHIFT_MASK) => self.step(-1),
            Key::Tab => {
                let mut m = self.model.borrow_mut();
                if let (true, Some(id)) = (m.view.multi, m.selected.clone().filter(|id| id != OTHER)) {
                    if !m.marked.remove(&id) { m.marked.insert(id.clone()); }
                    m.version += 1;
                    let (v, i) = (m.version, m.index.get(&id).copied());
                    if let Some(i) = i { m.items[i].version = v }
                }
                drop(m);
                self.step(1)
            }
            Key::BackSpace if self.text.text().is_empty() || !self.text.is_editable() => {
                // Held until the text was gone, which is not meant for the page
                if again { return true }
                let view = { let m = self.model.borrow(); m.view.parent.is_some().then(|| m.view.id.clone()) };
                match view { Some(view) => self.back(view), None => return false }
            }
            _ => return false,
        }
        true
    }

    /// One step back for each key press: a question, then the page, and from the one that the menu has opened with out of the
    /// window. A back end that does not go back holds up nobody, the next time closes it
    fn leave(self: &Rc<Self>, again: bool) {
        if again { return }
        if self.model.borrow_mut().confirm.take().is_some() { return self.refresh() }
        let page = { let m = self.model.borrow(); (m.view.parent.is_some() && m.view.id != m.entry && m.left.as_ref() != Some(&m.view.id)).then(|| m.view.id.clone()) };
        match page { Some(view) => self.back(view), None => self.close(Reason::Cancelled) }
    }
    fn back(&self, view: String) {
        {
            let mut m = self.model.borrow_mut();
            // From now on the user comes from somewhere, also on the first page
            if m.entry == view { m.entry.clear() }
            (m.acted, m.left) = (true, Some(view.clone()));
        }
        self.tell(FromShell::Back(Back { view }));
    }

    fn enter(self: &Rc<Self>) {
        let (input, view) = { let m = self.model.borrow(); (m.view.input, m.view.id.clone()) };
        if !matches!(input, Input::Text | Input::Secret) { return self.act(0) }
        let text = self.text.text().to_string();
        if input == Input::Secret { self.model.borrow_mut().changing = true; self.text.set_text(""); self.model.borrow_mut().changing = false }
        // A new try, so what went wrong before is over
        if self.model.borrow_mut().error.take().is_some() { self.refresh() }
        self.model.borrow_mut().acted = true;
        self.tell(FromShell::Submit(Text { view, text }));
    }

    fn act(self: &Rc<Self>, number: usize) { self.run(number, false) }
    /// `other`: what was typed instead of the selected row
    fn run(self: &Rc<Self>, number: usize, other: bool) {
        self.catch_up();
        let query = self.text.text().to_string();
        let pick = {
            let mut m = self.model.borrow_mut();
            let (id, action) = match (&m.selected, &m.view.other) {
                (selected, Some(o)) if (other || m.shown.is_empty() || selected.as_deref() == Some(OTHER)) && number == 0 && !query.is_empty() => (String::new(), Some(typed_action(o))),
                (Some(id), _) if !m.shown.is_empty() => (id.clone(), m.actions().get(number).cloned()),
                _ => return,
            };
            let Some(action) = action else { return };
            if m.index.get(&id).is_some_and(|&i| m.items[i].row.state.iter().any(|s| matches!(s, State::Disabled | State::Busy))) { return }
            // Used, so it stays selected when other rows come
            if !id.is_empty() { m.moved = true }
            let sure = m.confirm.as_ref().is_some_and(|(row, asked)| *row == id && asked.id == action.id);
            if action.confirm.is_some() && !sure { m.confirm = Some((id, action)); None }
            else {
                m.confirm = None;
                m.error = None;
                let ids = if m.view.multi { m.items.iter().map(|i| &i.row.id).filter(|i| m.marked.contains(*i)).cloned().collect() } else { vec![] };
                Some(Pick { view: m.view.id.clone(), id, ids, action: action.id, query })
            }
        };
        self.refresh();
        if let Some(pick) = pick { self.model.borrow_mut().acted = true; self.tell(FromShell::Pick(pick)) }
    }

    fn step(self: &Rc<Self>, by: i64) {
        self.catch_up();
        { let mut m = self.model.borrow_mut(); m.stepped = !m.shown.is_empty(); }
        let to = {
            let m = self.model.borrow();
            let n = m.shown.len() as i64;
            if n == 0 { return }
            let at = m.position().unwrap_or(0) as i64;
            if by.abs() > 1 && !m.heads.is_empty() { drop(m); return self.line(at as usize, by > 0) }
            // Single steps go around, larger ones stop at the end
            if by.abs() == 1 || by.abs() == m.columns() as i64 && !(0..n).contains(&(at + by)) { (at + by).rem_euclid(n) } else { (at + by).clamp(0, n - 1) }
        };
        self.select(to as usize, Some(by > 0));
    }

    /// One line up or down where not all of them are full, because of sections
    fn line(self: &Rc<Self>, at: usize, down: bool) {
        let to = {
            let m = self.model.borrow();
            let Some(from) = m.places.get(at).copied() else { return };
            // Around at the ends, as everywhere
            let (top, bottom) = (m.places.first().map_or(0.0, |r| r.y), m.places.last().map_or(0.0, |r| r.y));
            let y = if down { m.places.iter().map(|r| r.y).find(|y| *y > from.y).unwrap_or(top) } else { m.places.iter().rev().map(|r| r.y).find(|y| *y < from.y).unwrap_or(bottom) };
            let off = |p: &usize| (m.places[*p].x - from.x).abs() as i64;
            (0..m.places.len()).filter(|&p| m.places[p].y == y).min_by_key(off).unwrap_or(at)
        };
        self.select(to, Some(down));
    }

    /// Moves by as much as is visible, in the same column. Rows can have different heights
    fn leaf(self: &Rc<Self>, down: bool) {
        if self.body.leaf(down) { return }
        self.catch_up();
        { let mut m = self.model.borrow_mut(); m.stepped = !m.shown.is_empty(); }
        let to = {
            let m = self.model.borrow();
            let Some(at) = m.position() else { return };
            let (from, page) = (m.places[at], m.tall() + m.gap() - 1.0);
            if down { m.places.iter().position(|r| r.x == from.x && r.y >= from.y + page).unwrap_or(m.places.len() - 1) }
            else { m.places.iter().rposition(|r| r.x == from.x && r.y <= from.y - page).unwrap_or(0) }
        };
        self.select(to, Some(down));
    }

    /// `down`: the way that a key goes, which at the ends is not where the row is
    fn select(self: &Rc<Self>, to: usize, down: Option<bool>) {
        {
            let mut m = self.model.borrow_mut();
            let Some(&i) = m.shown.get(to) else { return };
            m.catch_up();
            let id = m.items[i].row.id.clone();
            let before = m.position();
            // The pointer or a click on the same row leaves its question there, so a second click is the answer
            if m.selected.as_ref() == Some(&id) { (m.moved, m.want) = (true, None); return }
            (m.selected, m.moved, m.want, m.confirm, m.wheel) = (Some(id), true, None, None, false);
            m.still = false;
            for cell in m.cells.values() { cell.root.remove_css_class("still") }
            m.follow();
            m.turn += spin(before.unwrap_or(0), to, down, m.columns());
        }
        self.head();
        self.moving();
        self.tell_selected();
    }

    // ---- Sliders

    fn on_track(&self, id: &str, x: f64, y: f64) -> Option<f64> {
        let m = self.model.borrow();
        let slider = m.cells.get(id).filter(|cell| cell.kind == Kind::Row)?.slider()?;
        let p = self.content.compute_point(slider, &graphene::Point::new(x as f32, y as f32))?;
        (p.x() > -16.0 && p.x() < slider.width() as f32 + 16.0).then(|| slider.part_at(p.x() as f64))
    }
    fn grab(self: &Rc<Self>, x: f64, y: f64) {
        self.model.borrow_mut().grab = None;
        let Some(at) = self.at(x, y) else { return };
        let Some((id, slider)) = self.model.borrow().slider(at) else { return };
        let part = self.on_track(&id, x, y);
        let card = self.model.borrow().cells.get(&id).is_some_and(|cell| cell.kind == Kind::Card);
        if part.is_none() && !card { return }
        self.model.borrow_mut().grab = Some(Grab { id: id.clone(), from: part.is_none().then_some((x, slider.part())), moved: part.is_some(), down: true });
        let Some(part) = part else { return };
        self.select(at, None);
        self.hold(&id, true);
        self.slide(&id, slider.whole(part), true);
    }
    fn drag(self: &Rc<Self>, x: f64, y: f64, dx: f64) {
        let Some((id, from, moved)) = self.model.borrow().grab.as_ref().filter(|g| g.down).map(|g| (g.id.clone(), g.from, g.moved)) else { return };
        if !moved {
            if dx.abs() < DRAG { return }
            self.model.borrow_mut().grab.as_mut().expect("grab").moved = true;
            let at = { let m = self.model.borrow(); m.index.get(&id).and_then(|i| m.shown.iter().position(|s| s == i)) };
            if let Some(at) = at { self.select(at, None) }
        }
        let slider = { let m = self.model.borrow(); m.index.get(&id).and_then(|&i| m.items[i].row.slider.clone()) };
        let Some(slider) = slider else { return };
        let part = match from {
            Some((_, part)) => part + (dx - DRAG.copysign(dx)) / self.model.borrow().cell_width(),
            None => { let m = self.model.borrow(); let Some(track) = m.cells.get(&id).and_then(|c| c.slider()) else { return }; let Some(p) = self.content.compute_point(track, &graphene::Point::new(x as f32, y as f32)) else { return }; track.part_at(p.x() as f64) }
        };
        self.slide(&id, slider.whole(part.clamp(0.0, 1.0)), true);
    }
    fn let_go(self: &Rc<Self>) {
        let Some(id) = self.model.borrow_mut().grab.as_mut().map(|g| { g.down = false; g.id.clone() }) else { return };
        self.hold(&id, false);
        if self.model.borrow().slid.as_ref().is_some_and(|s| s.id == id) { self.rest() }
    }
    fn hold(&self, id: &str, held: bool) { if let Some(slider) = self.model.borrow().cells.get(id).and_then(|cell| cell.slider()) { slider.hold(held) } }

    fn nudge(self: &Rc<Self>, up: bool) {
        let Some((id, slider)) = ({ let m = self.model.borrow(); m.position().and_then(|p| m.slider(p)) }) else { return };
        { let mut m = self.model.borrow_mut(); (m.stepped, m.moved, m.confirm) = (true, true, None) }
        self.slide(&id, slider.next(up), false);
        let this = self;
        let timer = glib::timeout_add_local_once(RESTS, glib::clone!(#[weak] this, move || { if let Some(slid) = &mut this.model.borrow_mut().slid { slid.rests = None } this.rest() }));
        if let Some(slid) = &mut self.model.borrow_mut().slid && let Some(old) = slid.rests.replace(timer) { old.remove() }
    }

    fn slide(self: &Rc<Self>, id: &str, value: f64, held: bool) {
        {
            let mut guard = self.model.borrow_mut();
            let m = &mut *guard;
            if m.slid.as_ref().is_some_and(|s| s.id != id) { drop(guard); self.tell_slide(true); guard = self.model.borrow_mut(); guard.forget_slide(); }
            let m = &mut *guard;
            m.version += 1;
            let (version, Some(&i)) = (m.version, m.index.get(id)) else { return };
            let Some(slider) = &mut m.items[i].row.slider else { return };
            let same = slider.value == value;
            slider.value = value;
            m.items[i].version = version;
            m.error = None;
            m.held = held;
            let slid = m.slid.get_or_insert_with(|| Slid { id: id.into(), value, told: None, theirs: None, timer: None, rests: None });
            slid.value = value;
            if let Some(rests) = slid.rests.take() { rests.remove() }
            if !same { slid.told = slid.told.map(|(told, _)| (told, false)) }
        }
        self.tell_slides();
        self.head();
        self.apply();
        self.model.borrow_mut().held = false;
    }
    fn tell_slide(&self, done: bool) {
        let slide = {
            let mut guard = self.model.borrow_mut();
            let m = &mut *guard;
            let Some(slid) = &mut m.slid else { return };
            if slid.told.is_some_and(|(value, told)| value == slid.value && (told || !done)) { return }
            slid.told = Some((slid.value, done));
            Slide { view: m.view.id.clone(), id: slid.id.clone(), value: slid.value, done }
        };
        self.tell(FromShell::Slide(slide));
    }
    fn tell_slides(self: &Rc<Self>) {
        if self.model.borrow().slid.as_ref().is_none_or(|s| s.timer.is_some() || s.told.is_some_and(|(value, _)| value == s.value)) { return }
        self.tell_slide(false);
        let this = self;
        let timer = glib::timeout_add_local_once(SLIDES, glib::clone!(#[weak] this, move || {
            if let Some(slid) = &mut this.model.borrow_mut().slid { slid.timer = None }
            this.tell_slides();
        }));
        if let Some(slid) = &mut self.model.borrow_mut().slid { slid.timer = Some(timer) }
    }
    fn rest(self: &Rc<Self>) {
        let this = self;
        {
            let mut m = self.model.borrow_mut();
            let Some(slid) = &mut m.slid else { return };
            if let Some(timer) = slid.timer.take() { timer.remove() }
            let ends = glib::timeout_add_local_once(OWNS, glib::clone!(#[weak] this, move || {
                { let mut m = this.model.borrow_mut(); if let Some(slid) = &mut m.slid { slid.rests = None } m.give_back() }
                this.refresh();
            }));
            if let Some(old) = slid.rests.replace(ends) { old.remove() }
        }
        self.tell_slide(true);
    }

    fn at(&self, x: f64, y: f64) -> Option<usize> {
        let p = self.content.compute_point(&self.stage, &graphene::Point::new(x as f32, y as f32))?;
        let (x, y) = (p.x() as f64, p.y() as f64);
        if x < 0.0 || y < 0.0 || y >= self.stage.height() as f64 { return None }
        let m = self.model.borrow();
        let y = y + m.motion.scroll.value;
        m.places.iter().position(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)
    }

    pub fn close(self: &Rc<Self>, reason: Reason) {
        if self.model.borrow().session.done { return }
        self.tell_slide(true);
        if let Some(hold) = self.model.borrow_mut().hold.take() { hold.remove() }
        let was_open = { let mut m = self.model.borrow_mut(); m.motion.fade.target = 0.0; std::mem::replace(&mut m.open, false) };
        server::menu_is(None);
        self.model.borrow_mut().session.done = true;
        // Behind a lock screen there are no frames to wait for
        if reason == Reason::Locked { self.model.borrow_mut().motion.fade.jump(0.0) }
        if !was_open || reason == Reason::Locked { self.finish(reason) }
        if !was_open { return }
        self.window.set_keyboard_mode(KeyboardMode::None);
        self.moving();
        self.window.queue_draw();
        // The compositor has the focus back where it was once it has seen a frame without keyboard mode
        let (this, id, frames) = (self, self.model.borrow().session.id, std::cell::Cell::new(0));
        self.window.add_tick_callback(glib::clone!(#[weak] this, #[upgrade_or] glib::ControlFlow::Break, move |window, _| {
            window.queue_draw();
            if frames.replace(frames.get() + 1) < 2 { return glib::ControlFlow::Continue }
            gtk4::prelude::WidgetExt::display(window).sync();
            if this.model.borrow().session.id == id { this.finish(reason) }
            glib::ControlFlow::Break
        }));
    }

    /// Tells the session that it is over
    fn finish(&self, reason: Reason) {
        self.tell_slide(true);
        let mut m = self.model.borrow_mut();
        m.session.done = true;
        if let Some(to) = m.session.to.take() { let _ = to.try_send(FromShell::Closed(Closed { reason })); }
    }

    // ---- Drawing

    fn head(&self) {
        let m = self.model.borrow();
        let v = &m.view;
        self.text.set_placeholder_text(v.placeholder.as_deref().or((v.input != Input::None).then_some("Search…")));
        let hint = v.hint.as_deref().filter(|t| !t.is_empty());
        self.hint.set_visible(hint.is_some());
        self.hint.set_text(hint.unwrap_or_default());
        self.search.set_height_request(if hint.is_some() { SEARCH_HINT } else { SEARCH });
        self.sign_is(v.icon.as_ref(), v.busy, hint.is_some());
        for (class, on) in [("secondary", v.accent == Accent::Secondary), ("tertiary", v.accent == Accent::Tertiary), ("off", v.accent == Accent::Off)] {
            for w in [self.search.upcast_ref::<gtk4::Widget>(), self.panel.upcast_ref()] { if on { w.add_css_class(class) } else { w.remove_css_class(class) } }
        }
        for (class, on) in [("grid", m.grid()), ("pictures", m.pictures)] { if on { self.panel.add_css_class(class) } else { self.panel.remove_css_class(class) } }
        // Above pictures it stays as wide as elsewhere
        self.search.set_halign(if m.pictures { gtk4::Align::Center } else { gtk4::Align::Fill });
        self.search.set_width_request(if m.pictures { NARROW.min(m.wide().0) } else { -1 });
        let asked = m.confirm.as_ref().map(|(_, action)| action);
        let confirm = asked.and_then(|action| action.confirm.clone());
        self.status.set_css_classes(match asked { Some(action) if action.danger => &["status", "confirm", "danger"], Some(_) => &["status", "confirm"], None => &["status"] });
        // Only what the menu itself finds worth saying. Not how many rows there are
        self.status.set_text(&confirm.or(v.status.clone()).unwrap_or_default());
        let other = v.other.as_ref().filter(|_| m.shown.is_empty() && !self.text.text().is_empty()).map(|a| a.label.as_str());
        let empty = v.empty.as_deref().filter(|_| !v.busy && m.items.iter().all(|i| i.row.id == OTHER)).filter(|t| !t.is_empty());
        let good = m.note.as_ref().map(|(text, _)| format!("{}  {text}", glyph("check")));
        let note = m.error.as_deref().or(good.as_deref()).or(v.text.as_deref().filter(|t| v.body.is_none() && !t.is_empty())).or(other).or(empty);
        self.note.set_visible(note.is_some());
        self.note.set_text(&cut(note.unwrap_or_default(), NOTE_MOST));
        self.note.set_css_classes(if m.error.is_some() { &["note", "error"] } else if good.is_some() { &["note", "good"] } else { &["note"] });
        self.body.show(v.body.as_ref());
        // Its corners go on in those of what is above
        if note.is_some() || v.body.is_some() { self.stage.add_css_class("under") } else { self.stage.remove_css_class("under") }
        if m.shown.is_empty() { self.body.root.add_css_class("alone") } else { self.body.root.remove_css_class("alone") }
        self.footer.set_visible(m.keyed && !m.shown.is_empty());
        let slides = m.position().and_then(|p| m.slider(p)).map(|(_, slider)| slider);
        self.moves.root.set_visible(slides.is_some());
        if let Some(slider) = slides {
            self.moves.label.set_text(slider.label.as_deref().unwrap_or("Adjust"));
            self.moves.key.set_text(if m.columns() == 1 { "←  →" } else { "Shift + ←  →" });
        }
        if m.keyed {
            let actions = if m.shown.is_empty() { vec![] } else { m.actions() };
            let mut keyed = actions.iter().filter(|a| a.key.is_some());
            for chip in &self.chips {
                let action = keyed.next();
                chip.root.set_visible(action.is_some());
                let Some(action) = action else { continue };
                chip.label.set_text(&action.label);
                chip.key.set_text(&key_name(action.key.as_deref().unwrap_or_default()));
                let asks = asked.is_some_and(|a| a.id == action.id);
                chip.root.set_css_classes(match (action.danger, asks) { (true, true) => &["chip", "danger", "asks"], (true, false) => &["chip", "danger"], (false, true) => &["chip", "asks"], _ => &["chip"] });
            }
        }
        self.panel.set_visible(!m.shown.is_empty() || note.is_some() || v.body.is_some() || m.motion.height.value > 1.0);
        drop(m);
        let turn = self.model.borrow().turn;
        self.cookie.set_shape(Shape { lobes: 9, size: 64.0, depth: 0.06, turn }, true);
    }

    /// The icon of the field. A picture is there without a shape around it, only while the page is busy that turns behind it
    fn sign_is(&self, icon: Option<&Icon>, busy: bool, high: bool) {
        let picture = icon.filter(|i| i.path.is_some() || i.app.is_some());
        self.sign.set_text(if picture.is_some() { "" } else { icon.and_then(|i| i.name.as_deref().map(glyph).or(i.text.as_deref())).unwrap_or("󰍉") });
        self.cookie.set_opacity(if picture.is_none() || busy { 1.0 } else { 0.0 });
        self.portrait.set_visible(picture.is_some());
        let Some(icon) = picture else { return self.icon.set_size_request(-1, -1) };
        let size = match icon.path.is_some() { false => 56, _ if high => SEARCH_HINT - 16, _ => SEARCH - 16 };
        // As much room as without the cookie, so the text next to it stays where it is
        self.icon.set_size_request(size.max(64), -1);
        self.portrait.set_pixel_size(if busy { 48 } else { size });
        // Not again for each key that is typed
        let name = icon.path.as_ref().map_or_else(|| icon.app.clone().unwrap_or_default(), |p| p.to_string_lossy().into_owned());
        if self.portrait.widget_name() == name { return }
        self.portrait.set_widget_name(&name);
        match &icon.path { Some(path) => self.portrait.set_from_file(Some(path)), None => self.portrait.set_icon_name(Some(&name)) }
    }

    /// Above and below the rows in the panel
    fn others(&self, inside: i32, text_only: bool) -> i32 {
        let note = if self.note.get_visible() { self.note.measure(gtk4::Orientation::Vertical, inside).1 } else { 0 };
        let footer = if self.footer.get_visible() { FOOTER } else { 0 };
        let max_body = if text_only { self.canvas.size().1 * 3 / 4 } else { self.canvas.size().1 * 2 / 5 };
        note + footer + self.body.height(inside, max_body)
    }

    /// After any change of rows, view or text
    fn refresh(self: &Rc<Self>) {
        if self.model.borrow().hold.is_some() { return }
        let typed = self.text.text();
        let query = typed.trim().to_lowercase();
        {
            let mut guard = self.model.borrow_mut();
            let m = &mut *guard;
            m.monitor = self.canvas.size();
            m.look();
            m.offer(typed.trim());
            let words: Vec<&str> = if m.view.input == Input::Filter { query.split_whitespace().collect() } else { vec![] };
            let full = m.items.iter().any(|item| item.row.weight > 0.0).then_some(query.as_str());
            // Not where the back end says that only titles count: these are lists of things to do, and Enter would do another one.
            // Nor where the order stays, as such a row could be above the one that was meant
            let loose = m.view.search == Search::All && m.view.sort == Sort::Match;
            let rows = m.view.layout != Layout::Text;
            // A second way to a row is only there while the page is as it was sent
            let whole = words.is_empty();
            let mut found: Vec<(i32, usize)> = m.items.iter().enumerate().filter(|(_, item)| rows && item.row.id != OTHER && (whole || !item.row.state.contains(&State::Shortcut))).filter_map(|(i, item)| Some((score(item, &words, full, loose)?, i))).collect();
            if !words.is_empty() && m.view.sort == Sort::Match { found.sort_by_key(|(score, _)| -score) }
            m.sections = words.is_empty() || m.view.sort != Sort::Match;
            m.shown = found.into_iter().map(|(_, i)| i).collect();
            if m.offered && rows {
                let i = m.index[OTHER];
                if m.view.other.as_ref().is_some_and(|o| o.when == When::Number) { m.shown.insert(0, i) } else { m.shown.push(i) }
            }
            m.keyed = m.has_keys();
            m.choose();
            if !m.still_asks() { m.confirm = None }
        }
        self.head();
        {
            let mut guard = self.model.borrow_mut();
            let m = &mut *guard;
            let (width, inside) = m.wide();
            let field = if self.hint.get_visible() { SEARCH_HINT } else { SEARCH };
            m.room = (m.monitor.1 - self.canvas.top(m.monitor.1) - field - if m.grid() { 4 } else { 3 } * PAD as i32 - self.others(width - 2 * PAD as i32, m.view.layout == Layout::Text) - EDGE) as f64;
            self.content.set_width_request(width);
            m.width = inside;
            m.wheel = false;
            m.motion.waves.target = if m.view.scan && m.open { 1.0 } else { 0.0 };
            m.lay_out();
            m.follow();
            self.settle(m);
            // Beside a preview the list does not become lower with fewer rows
            m.motion.height.target = if m.pane().is_some() && !m.shown.is_empty() { m.tall() } else { m.places.last().map_or(0.0, |r| r.y + r.h).min(m.tall()) };
            if let Some(width) = m.pane() { self.pane.set_width(width as i32) }
            self.pane.root.set_visible(m.pane().is_some());
        }
        self.moving();
        self.tell_selected();
    }

    /// Measures the rows that come into view, as each takes a third of a millisecond. All others are estimated
    fn settle(&self, m: &mut Model) {
        if m.view.lines < 2 { return }
        for _ in 0..4 {
            let (top, bottom) = (m.motion.scroll.value.min(m.motion.scroll.target) - ROW, m.motion.scroll.value.max(m.motion.scroll.target) + m.tall() + ROW);
            let first = m.places.partition_point(|r| r.y + r.h < top);
            let anchor = m.places.partition_point(|r| r.y + r.h < m.motion.scroll.value);
            let before = m.places.get(anchor).map_or(0.0, |r| r.y);
            let mut any = false;
            for p in first..m.places.len() {
                if m.places[p].y > bottom { break }
                let (width, lines) = (m.text_width(m.shown[p]), m.view.lines);
                let item = &mut m.items[m.shown[p]];
                if item.measured { continue }
                self.ruler.set_lines(lines.into());
                self.ruler.set_text(&item.row.title);
                item.height = (self.ruler.measure(gtk4::Orientation::Vertical, width as i32).1 as f64 + 28.0).max(64.0);
                (item.measured, any) = (true, true);
            }
            if !any { return }
            m.lay_out();
            // What is on the screen stays where it is
            let moved = m.places.get(anchor).map_or(0.0, |r| r.y) - before;
            m.motion.scroll.value += moved;
            m.motion.scroll.target += moved;
            for p in first..m.places.len().min(first + 40) {
                let at = m.places[p];
                if let Some(cell) = m.cells.get_mut(&m.items[m.shown[p]].row.id) { cell.at = at }
            }
            if !m.wheel { m.follow() }
        }
    }

    /// Starts the springs, if they are not running
    fn moving(self: &Rc<Self>) {
        let start = {
            let mut m = self.model.borrow_mut();
            if !animated() { let o = &mut m.motion; for s in [&mut o.fade, &mut o.height, &mut o.scroll, &mut o.waves] { s.jump(s.target) } }
            let start = !std::mem::replace(&mut m.motion.ticking, true);
            if start { m.motion.last = 0 }
            start
        };
        self.apply();
        if !start { return }
        let this = self;
        self.content.add_tick_callback(glib::clone!(#[weak] this, #[upgrade_or] glib::ControlFlow::Break, move |_, clock| {
            let going = {
                let mut m = this.model.borrow_mut();
                let now = clock.frame_time();
                let dt = if m.motion.last == 0 { 0.0 } else { ((now - m.motion.last) as f64 / 1e6).min(0.05) };
                m.motion.last = now;
                let o = &mut m.motion;
                // `|` and not `||`: every spring has to move
                let mut going = [&mut o.fade, &mut o.height, &mut o.scroll, &mut o.waves].into_iter().fold(false, |on, s| s.step(dt) | on);
                for cell in m.cells.values_mut() { for s in &mut cell.off { going |= s.step(dt) } }
                if m.view.busy && !m.view.scan && m.open && animated() {
                    m.turn += dt * 1.6;
                    this.cookie.set_shape(Shape { lobes: 9, size: 64.0, depth: 0.09, turn: m.turn }, false);
                    going = true;
                }
                if m.open && animated() && (m.view.scan || m.motion.waves.value > 0.0) {
                    if m.motion.waves.value == 0.0 { m.wave = 0.0 }
                    m.wave += dt / 4.5;
                    going = true;
                }
                this.cookie.set_waves(m.wave, m.motion.waves.value.clamp(0.0, 1.0));
                if m.open && animated() && (m.cells.values().any(|c| c.busy) || this.pane.running()) {
                    m.spin += dt * 2.4;
                    this.pane.turn(m.spin);
                    for cell in m.cells.values().filter(|c| c.busy) { cell.turn(m.spin) }
                    going = true;
                }
                m.motion.ticking = going;
                going
            };
            this.apply();
            if going { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        }));
    }

    fn apply(&self) {
        let mut guard = self.model.borrow_mut();
        let m = &mut *guard;
        self.settle(m);
        let (scroll, height) = (m.motion.scroll.value, m.motion.height.value.max(0.0));
        // What is visible now or will be, and a row more on each side
        let (top, bottom) = (scroll.min(m.motion.scroll.target) - ROW, scroll.max(m.motion.scroll.target) + m.motion.height.target.max(height) + ROW);
        let first = m.places.partition_point(|r| r.y + r.h < top);
        let wanted: Vec<usize> = (first..m.places.len()).take_while(|&p| m.places[p].y < bottom).collect();
        let ids: HashMap<&str, Kind> = wanted.iter().map(|&p| (m.items[m.shown[p]].row.id.as_str(), m.kind(m.shown[p]))).collect();
        let gone: Vec<String> = m.cells.iter().filter(|(id, c)| ids.get(id.as_str()) != Some(&c.kind)).map(|(id, _)| id.clone()).collect();
        for id in gone { let cell = m.cells.remove(&id).expect("cell"); cell.root.set_visible(false); m.spare.push(cell) }
        let look = Look { lines: m.view.lines, below: m.columns() > 1, marked: false, moves: false, held: m.held, picture: m.picture() };
        let danger = m.confirm.as_ref().is_some_and(|(_, action)| action.danger);
        let mut places = Vec::with_capacity(wanted.len());
        for p in wanted {
            let (item, at, kind) = (&m.items[m.shown[p]], m.places[p], m.kind(m.shown[p]));
            let id = &item.row.id;
            let on = m.selected.as_ref() == Some(id);
            let fresh = !m.cells.contains_key(id);
            if fresh {
                let cell = match m.spare.iter().position(|c| c.kind == kind) { Some(i) => m.spare.swap_remove(i), None => { let c = RowCell::new(kind); self.stage.add(&c.root); c } };
                m.cells.insert(id.clone(), cell);
            }
            let cell = m.cells.get_mut(id).expect("cell");
            if (fresh && !m.arrived.contains(id)) || m.still { cell.root.add_css_class("still") }
            if fresh { if m.arrived.contains(id) { cell.root.add_css_class("arrives") } else { cell.root.remove_css_class("arrives") } }
            if fresh {
                // Not animated from what it was before
                cell.root.set_visible(true);
                cell.off.iter_mut().for_each(|s| s.jump(0.0));
            } else if m.still {
                cell.off.iter_mut().for_each(|s| s.jump(0.0));
            } else if cell.at != at && animated() && kind != Kind::Grid {
                // From nearby at most. Rows that cross the whole list are only noise
                for (s, d) in cell.off.iter_mut().zip([cell.at.x - at.x, cell.at.y - at.y]) { let v = (s.value + d).clamp(-ROW, ROW); s.value = v; s.target = 0.0 }
            }
            cell.at = at;
            if fresh || cell.version != item.version { cell.version = item.version; cell.bind(&item.row, Look { marked: m.marked.contains(id), moves: !fresh, ..look }, &self.images) }
            if fresh || cell.root.has_css_class("selected") != on { cell.select(on, !fresh && !m.still) }
            cell.turned(p % 2 == 1);
            for (class, on) in CORNERS.map(|(class, bit)| (class, m.corners[p] & bit != 0)).into_iter().chain([("asks", on && danger)]) {
                if cell.root.has_css_class(class) != on { if on { cell.root.add_css_class(class) } else { cell.root.remove_css_class(class) } }
            }
            places.push((cell.root.clone().upcast(), Rect { x: at.x + cell.off[0].value, y: at.y + cell.off[1].value, ..at }));
        }
        let mut labels = self.heads.borrow_mut();
        let heads: Vec<_> = m.heads.iter().filter(|(_, r)| r.y + r.h > top && r.y < bottom).collect();
        while labels.len() < heads.len() { let l = gtk4::Label::builder().css_classes(["heading"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build(); self.stage.add(&l); labels.push(l) }
        for (n, label) in labels.iter().enumerate() {
            label.set_visible(n < heads.len());
            if let Some((text, at)) = heads.get(n) { label.set_text(text); places.push((label.clone().upcast(), *at)) }
        }
        self.stage.place(scroll, places);
        self.stage.resize(m.wide().1 as i32, height.round() as i32);
        // Nothing is left in it once its rows are gone and it has closed
        if m.shown.is_empty() && height <= 1.0 && m.motion.height.target == 0.0 && !self.note.get_visible() && m.view.body.is_none() { self.panel.set_visible(false) }
        self.content.set_opacity(m.motion.fade.value.clamp(0.0, 1.0));
        let hide = m.session.done && !m.open && m.motion.fade.value < 0.01 && self.window.is_visible();
        if hide {
            // Nothing of what was shown stays
            m.items.clear();
            m.index.clear();
            m.shown.clear();
            m.places.clear();
            m.heads.clear();
            m.selected = None;
            m.want = None;
            m.told = None;
            if let Some(timer) = m.peek.take() { timer.remove() }
            m.forget_slide();
            let cells: Vec<RowCell> = m.cells.drain().map(|(_, c)| c).collect();
            for mut cell in cells { cell.root.set_visible(false); cell.bind(&Row::default(), Look { lines: 1, ..Default::default() }, &self.images); m.spare.push(cell) }
            for label in labels.iter() { label.set_text(""); label.set_visible(false) }
            // Enough of each kind for the next window
            let mut kept = HashMap::new();
            m.spare.retain(|c| { let n = kept.entry(c.kind).or_insert(0); *n += 1; *n <= if c.kind == Kind::Grid { 100 } else { 24 } });
            m.changing = true;
            self.images.clear();
        }
        let ends = hide.then(|| m.motion.fade.jump(0.0));
        drop((guard, labels));
        if ends.is_some() { self.body.show(None); self.pane.clear(); self.stage.place(0.0, vec![]); self.text.set_text(""); self.model.borrow_mut().changing = false; self.window.set_visible(false) }
    }

    /// Times since the request came in, of the frames that the compositor says it has shown
    pub fn stats(&self) -> String {
        let m = self.model.borrow();
        let ms = |t: i64| (t - m.asked) as f64 / 1000.0;
        let shown: Vec<_> = m.frames.iter().filter(|(_, t)| t.presentation_time() != 0 && ms(t.presentation_time()) < 400.0).collect();
        let Some(first) = shown.first() else { return "nothing shown\n".into() };
        let mut gaps: Vec<f64> = shown.windows(2).map(|f| (f[1].1.presentation_time() - f[0].1.presentation_time()) as f64 / 1000.0).collect();
        gaps.sort_by(f64::total_cmp);
        let took = shown.iter().map(|(done, t)| (done - t.frame_time()) as f64 / 1000.0).fold(0.0, f64::max);
        format!("drawn {:.1} shown {:.1} frames {} gap {:.1} worst {:.1} work {:.1} rows {} widgets {}\n", ms(first.0), ms(first.1.presentation_time()), shown.len(),
            gaps.get(gaps.len() / 2).unwrap_or(&-1.0), gaps.last().unwrap_or(&-1.0), took, m.items.len(), m.cells.len() + m.spare.len())
    }
}

/// `ctrl+c`, `alt+shift+x`
fn is_key(name: &str, key: gdk::Key, mods: gdk::ModifierType) -> bool {
    let mut want = gdk::ModifierType::empty();
    let mut last = "";
    for part in name.split('+') {
        match part { "ctrl" => want |= gdk::ModifierType::CONTROL_MASK, "alt" => want |= gdk::ModifierType::ALT_MASK, "shift" => want |= gdk::ModifierType::SHIFT_MASK,
            "super" => want |= gdk::ModifierType::SUPER_MASK, part => last = part }
    }
    mods == want && key.to_lower().name().is_some_and(|n| n.eq_ignore_ascii_case(last))
}

/// Ctrl or Alt, with or without Shift
fn vi_shift(mods: gdk::ModifierType) -> bool { let rest = mods - gdk::ModifierType::SHIFT_MASK; rest == gdk::ModifierType::CONTROL_MASK || rest == gdk::ModifierType::ALT_MASK }

/// What Enter does with text that is no row
fn typed_action(other: &Other) -> Action { Action { confirm: other.confirm.clone(), danger: other.danger, ..Action::new(&other.id, &other.label) } }

impl Model {
    fn columns(&self) -> usize { match self.view.layout { Layout::Grid if self.view.columns == 0 => 10, Layout::Buttons if self.view.columns == 0 => 3, _ if self.view.columns > 0 => self.view.columns.into(), _ => 1 } }

    fn slider(&self, at: usize) -> Option<(String, Slider)> {
        let row = &self.items[*self.shown.get(at)?].row;
        let ready = !row.state.iter().any(|s| matches!(s, State::Disabled | State::Busy)) && matches!(self.kind(self.shown[at]), Kind::Row | Kind::Card);
        Some((row.id.clone(), row.slider.clone().filter(|_| ready)?))
    }
    fn slides(&self) -> bool { self.position().is_some_and(|p| self.slider(p).is_some()) }
    fn own(&mut self, row: &mut Row) {
        let Some(slid) = self.slid.as_mut().filter(|s| s.id == row.id) else { return };
        let Some(slider) = &mut row.slider else { return };
        slid.theirs = Some(slider.clone()).filter(|s| s.value != slid.value);
        slider.value = slid.value;
    }
    fn give_back(&mut self) {
        let Some(Slid { id, theirs, .. }) = self.forget_slide() else { return };
        let (Some(theirs), Some(&i)) = (theirs, self.index.get(&id)) else { return };
        let mut row = self.items[i].row.clone();
        row.slider = Some(theirs);
        self.put(row);
    }
    fn forget_slide(&mut self) -> Option<Slid> {
        let mut slid = self.slid.take()?;
        for timer in [slid.timer.take(), slid.rests.take()].into_iter().flatten() { timer.remove() }
        Some(slid)
    }

    fn put(&mut self, mut row: Row) {
        self.own(&mut row);
        self.version += 1;
        let lower = |t: &Option<String>| t.as_deref().unwrap_or_default().to_lowercase();
        let more = if self.view.search == Search::Title { lower(&row.keywords) } else { format!("{} {} {}", lower(&row.subtitle), lower(&row.hint), lower(&row.keywords)) };
        let item = Item { title: row.title.to_lowercase(), more, height: 0.0, measured: false, version: self.version, row };
        match self.index.get(&item.row.id) {
            Some(&i) => self.items[i] = item,
            None => { self.index.insert(item.row.id.clone(), self.items.len()); self.items.push(item) }
        }
    }
    /// `shown` and `places` are about the items, and a frame can come before there are new ones
    fn empty(&mut self) { self.items.clear(); self.index.clear(); self.shown.clear(); self.places.clear(); self.corners.clear(); self.heads.clear() }

    /// Exactly these, in this order. What did not change is not drawn again
    fn set(&mut self, rows: Vec<Row>) {
        self.catch_up();
        if self.open && !self.shown.is_empty() && glib::monotonic_time() - self.typed > 400_000 && self.view.scan {
            self.still = false;
            for cell in self.cells.values() { cell.root.remove_css_class("still") }
            self.arrived = rows.iter().filter(|row| !self.index.contains_key(&row.id)).map(|row| row.id.clone()).collect();
        }
        // On a page that the back end searches the first row is the best one, until the user has chosen another
        // Nor does the typed text stay selected, if it only was as nothing else was there
        let at = self.position().filter(|_| self.moved || self.view.input != Input::Query && self.selected.as_deref() != Some(OTHER));
        let mut old: HashMap<String, Item> = std::mem::take(&mut self.items).into_iter().map(|i| (i.row.id.clone(), i)).collect();
        self.index.clear();
        let other = old.remove(OTHER).map(|i| i.row);
        for mut row in rows.into_iter().chain(other) {
            self.own(&mut row);
            match old.remove(&row.id).filter(|item| item.row == row) {
                Some(item) if !self.index.contains_key(&item.row.id) => { self.index.insert(item.row.id.clone(), self.items.len()); self.items.push(item) }
                _ => self.put(row),
            }
        }
        // A frame can come before `refresh`
        (self.shown, self.places, self.corners) = (vec![], vec![], vec![]);
        self.heads.clear();
        self.marked.retain(|id| self.index.contains_key(id));
        // The selection stays where it is, by name or else by place
        if let Some(at) = at { self.moved = true; self.near = Some(at) }
    }

    /// The selection no longer waits for the rows of a new text. Returns whether it did
    fn catch_up(&mut self) -> bool { self.stale.take().map(|timer| timer.remove()).is_some() }

    /// What is selected among the rows that are shown
    fn choose(&mut self) {
        let there = |id: &String| self.index.get(id).is_some_and(|i| self.shown.contains(i));
        if self.want.as_ref().is_some_and(there) { self.selected = self.want.take(); self.moved = true }
        let known = self.selected.as_ref().is_some_and(there);
        let near = self.near.take().filter(|_| !known).and_then(|p| self.beside(p));
        let first = self.shown.first().map(|&i| &self.items[i].row.id);
        // The typed text is a row of the new text, and does not come from the back end
        let waits = self.stale.is_some() && first.is_none_or(|id| id != OTHER);
        if !known || !self.moved && !waits { self.selected = self.shown.get(near.unwrap_or(0)).map(|&i| self.items[i].row.id.clone()) }
        // It is only selected as nothing else is there, so it makes way for a row that comes
        if !known && self.selected.as_deref() == Some(OTHER) { self.moved = false }
    }

    /// Whether the tiles are pictures depends on all rows
    fn look(&mut self) {
        let pictures = self.view.layout == Layout::Tiles && (self.view.width == Width::Wide || self.items.iter().any(|i| i.row.image.is_some()));
        if std::mem::replace(&mut self.pictures, pictures) != pictures { for i in &mut self.items { i.height = 0.0 } }
    }
    /// Whether the keys need their line below the rows. It is there for a row without them too, or the window would change
    /// its height whenever the selection moves
    fn has_keys(&self) -> bool {
        let keyed = |actions: &[Action]| actions.iter().any(|a| a.key.is_some());
        let view = keyed(&self.view.actions);
        self.shown.iter().map(|&i| &self.items[i].row).filter(|row| row.id != OTHER).any(|row| row.slider.is_some() || if row.actions.is_empty() { view } else { keyed(&row.actions) })
    }

    /// The typed text as a row, if the view wants that
    fn offer(&mut self, typed: &str) {
        let other = self.view.other.as_ref().filter(|o| !typed.is_empty() && match o.when { When::Nomatch => false, When::Always => true, When::Number => number(typed) });
        self.offered = other.is_some();
        let Some(other) = other else { return };
        let mut row = Row { hint: Some(other.label.clone()), icon: other.icon.clone().or(Icon::name("edit")), ..Row::new(OTHER, typed) };
        // Among cards it is one too
        if self.view.layout == Layout::Tiles && !self.pictures && self.items.iter().any(|i| i.row.value.is_some() && i.row.id != OTHER) { (row.title, row.value) = (other.label.clone(), Some(typed.into())) }
        if self.index.get(OTHER).is_none_or(|&i| self.items[i].row != row) { self.put(row) }
    }

    fn kind(&self, item: usize) -> Kind {
        match self.view.layout {
            Layout::Tiles if self.pictures => Kind::Picture,
            Layout::Tiles if self.items[item].row.value.is_some() || self.items[item].row.slider.is_some() => Kind::Card,
            Layout::Tiles => Kind::Tile,
            Layout::Buttons => if self.columns() > 2 { Kind::Button } else { Kind::Answer },
            Layout::Grid => Kind::Grid,
            _ => Kind::Row,
        }
    }
    /// The size of the picture of a tile
    fn picture(&self) -> (i32, i32) { let w = self.cell_width() - 2.0 * INSIDE as f64; (w as i32, (w * 9.0 / 16.0).round() as i32) }
    fn reindex(&mut self) { self.index = self.items.iter().enumerate().map(|(i, item)| (item.row.id.clone(), i)).collect() }

    fn actions(&self) -> Vec<Action> {
        if let (Some(OTHER), Some(other)) = (self.selected.as_deref(), &self.view.other) { return vec![typed_action(other)] }
        let row = self.selected.as_ref().and_then(|id| self.index.get(id)).map(|&i| &self.items[i].row.actions).filter(|a| !a.is_empty());
        let all = row.unwrap_or(&self.view.actions);
        if all.is_empty() { vec![Action::new("open", "Open")] } else { all.clone() }
    }
    /// The question is about the row that is selected and what can be done with it. Rows can go or change by themselves
    fn still_asks(&self) -> bool {
        let Some((id, action)) = &self.confirm else { return true };
        // About the typed text
        if id.is_empty() { return self.offered || self.shown.is_empty() }
        let ready = |&i: &usize| !self.items[i].row.state.iter().any(|s| matches!(s, State::Disabled | State::Busy));
        self.selected.as_ref() == Some(id) && self.index.get(id).is_some_and(ready) && self.actions().contains(action)
    }
    fn position(&self) -> Option<usize> { let i = *self.index.get(self.selected.as_ref()?)?; self.shown.iter().position(|&s| s == i) }

    /// The place for the selection when the row there is gone. Not that of the typed text, which would be something else
    /// than what the user has selected, unless nothing else is there
    fn beside(&self, at: usize) -> Option<usize> {
        let at = at.min(self.shown.len().checked_sub(1)?);
        Some((0..=at).rev().chain(at + 1..self.shown.len()).find(|&p| self.items[self.shown[p]].row.id != OTHER).unwrap_or(at))
    }

    /// The row that is selected when the selected one is among those that go
    fn neighbour(&self, gone: &[String]) -> Option<String> {
        let at = self.position().filter(|_| self.selected.as_ref().is_some_and(|s| gone.contains(s)))?;
        let id = |&i: &usize| Some(&self.items[i].row.id).filter(|id| *id != OTHER && !gone.contains(id)).cloned();
        self.shown[at..].iter().find_map(id).or_else(|| self.shown[..at].iter().rev().find_map(id))
    }

    fn cell_width(&self) -> f64 { let c = self.columns() as f64; ((self.width - self.gap() * (c - 1.0)) / c).floor() }
    /// Between two rows
    fn gap(&self) -> f64 { if self.pictures || self.view.layout == Layout::Buttons { WIDE_GAP } else { GAP } }
    fn text_width(&self, item: usize) -> f64 { self.cell_width() - 56.0 - if self.items[item].row.icon.is_some() { 72.0 } else { 0.0 } }

    fn lay_out(&mut self) {
        let (columns, w, gap) = (self.columns(), self.cell_width(), self.gap());
        let lines = self.view.lines;
        let (mut y, all) = (0.0, self.shown.len());
        let (mut places, mut corners, mut heads) = (Vec::with_capacity(all), vec![0; all], vec![]);
        let picture = self.picture().1 as f64 + CAPTION;
        let mut p = 0;
        while p < all {
            let section = |p: usize| self.items[self.shown[p]].row.section.as_deref().filter(|s| self.sections && !s.is_empty());
            let here = section(p);
            // A block of its own
            let first = p == 0 || section(p - 1) != here;
            let end = (p + 1..(p + columns).min(all)).find(|&q| section(q) != here).unwrap_or((p + columns).min(all));
            let last = end == all || section(end) != here;
            if first {
                if p > 0 { y += APART }
                if let Some(text) = here {
                    let x = match self.view.layout { Layout::Tiles | Layout::Buttons | Layout::Grid => 16.0, _ if self.items[self.shown[p]].row.icon.is_some() => 82.0, _ => 28.0 };
                    heads.push((text.to_string(), Rect { x, y, w: self.width - x, h: HEAD }));
                    y += HEAD;
                }
            }
            for (at, bit, on) in [(p, 1, first), (end - 1, 2, first), (p, 4, last), (end - 1, 8, last)] { if on { corners[at] |= bit } }
            let mut h: f64 = 0.0;
            for n in p..end {
                let i = self.shown[n];
                let (text, kind) = (self.text_width(i), self.kind(i));
                let item = &mut self.items[i];
                if item.height == 0.0 {
                    // Only rows are as high as their text. In a tile there is room for two lines
                    item.measured = kind != Kind::Row || item.row.image.is_some();
                    item.height = match kind {
                        Kind::Tile => TILE,
                        Kind::Card => CARD,
                        Kind::Button => BUTTON,
                        Kind::Answer => ANSWER,
                        Kind::Picture => picture,
                        Kind::Grid => CELL,
                        _ if item.row.image.is_some() => (HEIGHT + 2 * AROUND) as f64,
                        _ if lines > 1 => {
                            let lines = item.row.title.lines().map(|l| (l.chars().count() as f64 * 9.0 / text).ceil().max(1.0)).sum::<f64>().min(lines.into());
                            (lines * 23.0 + 28.0).max(64.0)
                        }
                        _ => ROW,
                    };
                }
                h = h.max(item.height);
            }
            for n in 0..end - p { places.push(Rect { x: n as f64 * (w + gap), y, w, h }) }
            y += h + gap;
            p = end;
        }
        (self.places, self.corners, self.heads) = (places, corners, heads);
    }

    fn grid(&self) -> bool { self.view.layout == Layout::Grid }
    /// Of the window, and of what is inside of the panel. The style sheet has the padding between them
    fn wide(&self) -> (i32, f64) {
        let most = self.monitor.0 - 2 * EDGE;
        if self.grid() { return (836, 796.0) }
        if self.pane().is_some() { return (WIDEST.min(most), LIST) }
        let w = if self.view.width == Width::Wide { WIDEST } else if self.view.lines > 1 && self.view.layout != Layout::Tiles { WIDE } else { 760 }.min(most);
        let w = match (self.view.layout, self.columns() as i32) {
            (Layout::Buttons, ..=2) => NARROW.min(most),
            // As wide as they are
            (Layout::Buttons, n) => (n * BUTTON as i32 + (n - 1) * WIDE_GAP as i32 + 2 * PAD as i32).min(most),
            _ => w,
        };
        (w, w as f64 - 2.0 * if self.pictures { FRAME } else { PAD })
    }
    /// How wide the preview is, if there is one and room for it
    fn pane(&self) -> Option<f64> { Some((WIDEST.min(self.monitor.0 - 2 * EDGE)) as f64 - 3.0 * PAD - LIST).filter(|w| self.view.preview && *w >= LEAST) }
    fn row(&self) -> f64 { if self.view.layout == Layout::Buttons { if self.columns() > 2 { BUTTON } else { ANSWER } } else if self.grid() { CELL } else if self.pictures { self.picture().1 as f64 + CAPTION } else { ROW } }
    /// The rows that are visible at once. Those with a fixed height are never cut
    fn tall(&self) -> f64 {
        let gap = self.gap();
        let (row, whole) = (self.row() + gap, |room: f64| ((room + gap) / (self.row() + gap)).floor());
        match self.view.layout {
            _ if self.pictures => whole((self.monitor.1 as f64 * 0.7).min(self.room)).clamp(1.0, 3.0) * row - gap,
            Layout::Buttons => whole(self.room).clamp(1.0, 3.0) * row - gap,
            Layout::Grid => whole(self.room).clamp(1.0, ROWS) * row - GAP,
            // As much as of a list, but no half tiles. With headings between them they do not fit that way
            Layout::Tiles if self.heads.is_empty() => {
                let tile = self.places.first().map_or(TILE, |r| r.h) + GAP;
                ((self.room + GAP) / tile).floor().clamp(1.0, (ROWS * row / tile).round().max(1.0)) * tile - GAP
            }
            _ => (ROWS * row - GAP).min(self.room).max(ROW),
        }
    }
    fn end(&self) -> f64 { (self.places.last().map_or(0.0, |r| r.y + r.h) - self.tall()).max(0.0) }

    /// Keeps the selected row in view, with something of its neighbours
    fn follow(&mut self) {
        let end = self.end();
        let Some(r) = self.position().and_then(|p| self.places.get(p)).copied() else { return };
        let tall = self.tall();
        // A grid and tiles only ever show whole rows
        let near = if self.grid() || self.pictures || self.view.layout == Layout::Buttons || self.view.layout == Layout::Tiles && self.heads.is_empty() { 0.0 } else { 40.0f64.min((tall - r.h).max(0.0) / 2.0) };
        self.motion.scroll.target = self.motion.scroll.target.max(r.y + r.h + near - tall).min((r.y - near).max(0.0)).clamp(0.0, end);
    }
}

/// How far the cookie of the field turns with the selection: a little for the next row, also the one below in a grid, and
/// the further the more rows are skipped, but never so far that nobody can see which way
fn spin(from: usize, to: usize, down: Option<bool>, columns: usize) -> f64 {
    const MOST: f64 = 3.5;
    let (down, skipped) = (down.unwrap_or(to > from), to.abs_diff(from));
    let next = skipped <= columns && down == (to > from);
    let turn = if next || skipped < 2 { 0.12 } else { MOST * (0.3 * skipped as f64 / MOST).tanh() };
    if down { turn } else { -turn }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cookie_turns_the_way_of_the_key() {
        assert_eq!((spin(3, 4, Some(true), 1), spin(4, 3, Some(false), 1), spin(4, 3, None, 1)), (0.12, -0.12, -0.12));
        // The row below in a grid is the next one
        assert_eq!((spin(3, 13, Some(true), 10), spin(13, 3, Some(false), 10)), (0.12, -0.12));
        // Around the ends, with one row, few and many
        assert_eq!(spin(0, 0, Some(false), 1), -0.12);
        let around = [2, 5, 9, 40, 2000].map(|last| spin(0, last, Some(false), 1));
        assert!(around[0] < -0.5 && around.windows(2).all(|w| w[1] <= w[0]) && around[4] >= -3.5, "{around:?}");
        assert_eq!(spin(9, 0, Some(true), 1), -around[2]);
        // Also if there are not more than a line of a grid
        assert!(spin(0, 2, Some(false), 3) < -0.5);
    }

    /// A page that the back end searches, with these rows. It is drawn by nobody
    fn page(ids: &[&str]) -> Model {
        let still = || Spring::new(0.0, EFFECTS);
        let mut m = Model {
            session: Session::default(), view: View { input: Input::Query, ..Default::default() }, items: vec![], index: HashMap::new(), shown: vec![], places: vec![], corners: vec![], heads: vec![], sections: false, pictures: false, offered: false, keyed: false, cells: HashMap::new(), spare: vec![],
            selected: None, moved: false, stepped: false, want: None, stale: None, near: None, still: true, wheel: false, quiet: false, width: 0.0, monitor: (0, 0), room: 0.0, marked: HashSet::new(), pages: HashMap::new(), fresh: true, confirm: None, told: None, peeked_at: 0, peek: None, entry: String::new(), acted: false, left: None, error: None, note: None,
            motion: Motion { fade: still(), height: still(), scroll: still(), waves: still(), last: 0, ticking: false },
            open: false, hold: None, query_sent: None, changing: false, version: 0, turn: 0.0, spin: 0.0, wave: 0.0, arrived: HashSet::new(), typed: 0, pointer: None, slid: None, grab: None, held: false, asked: 0, frames: vec![],
        };
        set(&mut m, ids);
        m
    }
    fn all(m: &mut Model) { m.shown = (0..m.items.len()).collect(); m.choose() }
    fn set(m: &mut Model, ids: &[&str]) { m.set(ids.iter().map(|id| Row::new(*id, *id)).collect()); all(m) }
    /// As `typed` does after the selection was moved
    fn typed(m: &mut Model) { (m.moved, m.want) = (false, None); m.stale = Some(glib::timeout_add_local_once(LATE, || {})); all(m) }

    #[test]
    fn the_selection_moves_with_the_rows() {
        let mut m = page(&["a", "b", "c"]);
        assert_eq!(m.selected.as_deref(), Some("a"));
        for wait in [false, true] {
            (m.selected, m.moved) = (Some("b".into()), true);
            typed(&mut m);
            assert_eq!(m.selected.as_deref(), Some("b"), "not on the first of the old rows, until there are new ones");
            // What else changes on the page is not what it waits for
            all(&mut m);
            assert_eq!(m.selected.as_deref(), Some("b"));
            // Enter, or no answer
            if wait { assert!(m.catch_up()); all(&mut m); assert_eq!(m.selected.as_deref(), Some("a")) }
            else { set(&mut m, &["c", "b"]); assert_eq!(m.selected.as_deref(), Some("c"), "the best match, although the old one is still there"); set(&mut m, &["a", "b", "c"]) }
            assert!(!m.catch_up());
        }
        // A number is a row of its own at once
        (m.selected, m.moved) = (Some("b".into()), true);
        typed(&mut m);
        m.put(Row::new(OTHER, "45"));
        m.shown = vec![3, 0, 1, 2];
        m.choose();
        assert_eq!(m.selected.as_deref(), Some(OTHER));
        m.catch_up();
    }

    #[test]
    fn keys_of_the_rows_that_are_shown() {
        let key = |id: &str| Action { key: Some("alt+x".into()), ..Action::new(id, id) };
        let mut m = page(&["with", "without"]);
        m.items[0].row.actions = vec![Action::new("open", "Open"), key("off")];
        assert!(m.has_keys(), "also while the other one is selected");
        m.shown = vec![1];
        assert!(!m.has_keys());
        // Those of the view are for rows that have none of their own
        m.view.actions = vec![Action::new("open", "Open"), key("forget")];
        assert!(m.has_keys());
        m.items[1].row.actions = vec![Action::new("open", "Open")];
        assert!(!m.has_keys());
    }

    #[test]
    fn numbers() {
        for text in ["10", " -3 ", "+5", "2.5", "2,5", "45 %", "45%"] { assert!(number(text), "{text}") }
        for text in ["", "%", "-", "1.", ".5", "1 2", "10a", "kitchen 10", "1.2.3"] { assert!(!number(text), "{text}") }
    }

    #[test]
    fn names_of_keys() {
        for (key, name) in [("alt+p", "Alt+P"), ("ctrl+return", "Ctrl+Enter"), ("alt+shift+delete", "Alt+Shift+Delete"), ("f5", "F5")] { assert_eq!(key_name(key), name) }
    }

    /// The titles in the order for `query`, each with its weight
    fn found(query: &str, rows: &[(&'static str, f64)]) -> Vec<&'static str> { matches(query, rows, true) }
    fn matches(query: &str, rows: &[(&'static str, f64)], loose: bool) -> Vec<&'static str> {
        let words: Vec<&str> = query.split_whitespace().collect();
        let full = rows.iter().any(|(_, weight)| *weight > 0.0).then_some(query);
        let mut found: Vec<_> = rows.iter().filter_map(|&(title, weight)| {
            let item = Item { row: Row { weight, ..Row::new(title, title) }, title: title.to_lowercase(), more: "tool".into(), height: 0.0, measured: false, version: 0 };
            Some((score(&item, &words, full, loose)?, title))
        }).collect();
        found.sort_by_key(|(score, _)| -score);
        found.into_iter().map(|(_, title)| title).collect()
    }

    #[test]
    fn without_weights_only_the_match_counts() {
        assert_eq!(found("note", &[("Keynote", 0.0), ("Big Notes", 0.0), ("Notebook", 0.0), ("Notes", 0.0)]), ["Notes", "Notebook", "Big Notes", "Keynote"]);
        assert_eq!(found("note", &[("Notes", 0.0), ("None other", 0.0)]), ["Notes", "None other"]);
    }

    #[test]
    fn letters_that_are_only_somewhere() {
        let rows = [("Suspend", 0.0), ("Shut down", 0.0), ("Wind sd", 0.0)];
        assert_eq!(matches("sd", &rows, true), ["Wind sd", "Suspend", "Shut down"]);
        assert_eq!(matches("sd", &rows, false), ["Wind sd"]);
        // Words may still come in any order
        assert_eq!(matches("down sh", &rows, false), ["Shut down"]);
    }

    #[test]
    fn used_ones_win_among_matches() {
        assert_eq!(found("note", &[("Notes", 0.0), ("Big Notes", 0.8)]), ["Big Notes", "Notes"]);
        // Once some weeks ago is not enough for that
        assert_eq!(found("note", &[("Notes", 0.0), ("Big Notes", 0.1)]), ["Notes", "Big Notes"]);
        // Of two that are used, the one that is used more
        assert_eq!(found("note", &[("Notes", 0.4), ("Big Notes", 0.6)]), ["Big Notes", "Notes"]);
        // The use counts more than the length
        assert_eq!(found("note", &[("Notes", 0.9), ("Notes of a very long title", 0.93)]), ["Notes of a very long title", "Notes"]);
    }

    #[test]
    fn the_match_still_matters() {
        assert_eq!(found("notes", &[("Notes and more", 1.0), ("Notes", 0.0)]), ["Notes", "Notes and more"]);
        assert_eq!(found("note", &[("Keynote", 1.0), ("Notes", 0.0)]), ["Notes", "Keynote"]);
        assert_eq!(found("note", &[("Nice old text editor", 1.0), ("Keynote", 0.0)]), ["Keynote", "Nice old text editor"]);
    }
}
