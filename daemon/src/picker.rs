//! The window of all menus. It exists once and shows what the current session sends.
use crate::{blob::{Blob, Shape}, cell::{Cell as RowCell, IMAGE, Images, Kind, glyph}, server, spring::*, stage::{Rect, Stage}};
use async_channel::Sender;
use gtk4::{gdk, glib, graphene, prelude::*};
use gtk4_layer_shell::{KeyboardMode, Layer as Shell, LayerShell};
use protocol::*;
use std::{cell::RefCell, collections::{HashMap, HashSet}, rc::Rc, time::Duration};

const MARGIN: i32 = 60;
const SEARCH: i32 = 88;
const PAD: f64 = 12.0;
const GAP: f64 = 4.0;
const ROW: f64 = 72.0;
const WIDE: i32 = 860;
/// Opacity of the first frame
const VISIBLE: f64 = 0.4;
/// Rows that are visible at once
const ROWS: f64 = 7.0;
/// A cell of a grid
const CELL: f64 = 76.0;
/// How long a window or a new page waits for its first rows
const PATIENCE: Duration = Duration::from_millis(40);

struct Item { row: Row, title: String, more: String, height: f64, measured: bool, version: u64 }

#[derive(Default)]
struct Session { id: u64, name: String, to: Option<Sender<FromShell>>, done: bool }

#[derive(Default)]
struct Saved { query: String, id: Option<String> }

struct Motion { fade: Spring, height: Spring, scroll: Spring, last: i64, ticking: bool }

struct Model {
    session: Session,
    view: View,
    items: Vec<Item>,
    index: HashMap<String, usize>,
    shown: Vec<usize>,
    places: Vec<Rect>,
    cells: HashMap<String, RowCell>,
    spare: Vec<RowCell>,
    selected: Option<String>,
    /// The user has moved the selection, so new rows do not
    moved: bool,
    /// The rows are other ones than before, as after typing. Nothing fades or slides until the selection is moved:
    /// the widgets are used again, so the old selection would fade out somewhere further down
    still: bool,
    /// Scrolled with the wheel, away from the selected row
    wheel: bool,
    /// Drawn once at the start, invisible, so everything is loaded
    quiet: bool,
    width: f64,
    marked: HashSet<String>,
    pages: HashMap<String, Saved>,
    confirm: Option<(String, String)>,
    error: Option<String>,
    motion: Motion,
    open: bool,
    /// Nothing is drawn until there are rows or this one is over
    hold: Option<glib::SourceId>,
    query_sent: Option<glib::SourceId>,
    changing: bool,
    version: u64,
    turn: f64,
    pointer: Option<(f64, f64)>,
    asked: i64,
    frames: Vec<(i64, gdk::FrameTimings)>,
}

pub struct Picker {
    window: gtk4::Window,
    content: gtk4::Box,
    search: gtk4::Box,
    cookie: Blob,
    sign: gtk4::Label,
    text: gtk4::Text,
    status: gtk4::Label,
    note: gtk4::Label,
    panel: gtk4::Box,
    stage: Stage,
    ruler: gtk4::Label,
    images: Images,
    model: RefCell<Model>,
}

/// Every word has to be somewhere. Start of the title, start of a word, inside of it, the rest.
/// For a row that is used, the start of a word is as good as that of the title, so only the use decides between those.
/// `full`, the whole title, is always the best match
fn score(item: &Item, words: &[&str], full: Option<&str>) -> Option<i32> {
    if full == Some(&item.title) { return Some(i32::MAX) }
    let weight = item.row.weight.clamp(0.0, 1.0);
    words.iter().map(|word| Some(match item.title.find(word) {
        Some(0) => 1000,
        Some(at) if !item.title[..at].ends_with(char::is_alphanumeric) => 700 + (300.0 * (weight * 4.0).min(1.0)) as i32,
        Some(_) => 400,
        None if item.more.contains(word) => 200,
        None if words.len() == 1 => {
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
        let status = gtk4::Label::builder().css_classes(["status"]).valign(gtk4::Align::Center).ellipsize(gtk4::pango::EllipsizeMode::End).build();
        let search = gtk4::Box::builder().css_classes(["search"]).spacing(20).height_request(SEARCH).build();
        for w in [icon.upcast_ref::<gtk4::Widget>(), text.upcast_ref(), status.upcast_ref()] { search.append(w) }
        let note = gtk4::Label::builder().css_classes(["note"]).wrap(true).xalign(0.0).visible(false).build();
        let stage = Stage::new();
        let ruler = gtk4::Label::builder().css_classes(["title", "long"]).wrap(true).wrap_mode(gtk4::pango::WrapMode::WordChar)
            .ellipsize(gtk4::pango::EllipsizeMode::End).build();
        stage.add(&ruler);
        ruler.set_child_visible(false);
        let panel = gtk4::Box::builder().css_classes(["panel"]).orientation(gtk4::Orientation::Vertical).build();
        panel.append(&note);
        panel.append(&stage);
        let content = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(PAD as i32).halign(gtk4::Align::Center).valign(gtk4::Align::Start)
            .margin_top(MARGIN).build();
        content.append(&search);
        content.append(&panel);
        let (width, height) = (WIDE + 2 * MARGIN, MARGIN + SEARCH + 4 * PAD as i32 + (ROWS * (CELL + GAP)) as i32 + 100);
        let window = gtk4::Window::builder().application(app).css_classes(["picker"]).child(&content).default_width(width).default_height(height).build();
        window.init_layer_shell();
        window.set_namespace(Some("wayland-shell-picker"));
        window.set_layer(Shell::Overlay);
        window.set_exclusive_zone(-1);
        window.set_size_request(width, height);

        let still = |kind| Spring::new(0.0, kind);
        let model = Model {
            session: Session { done: true, ..Default::default() }, view: View::default(), items: vec![], index: HashMap::new(), shown: vec![], places: vec![], cells: HashMap::new(), spare: vec![],
            selected: None, moved: false, still: true, wheel: false, quiet: false, width: 0.0, marked: HashSet::new(), pages: HashMap::new(), confirm: None, error: None,
            motion: Motion { fade: still(EFFECTS), height: still(motion().default), scroll: still(SCROLL), last: 0, ticking: false },
            open: false, hold: None, query_sent: None, changing: false, version: 0, turn: 0.0, pointer: None, asked: 0, frames: vec![],
        };
        let picker = Rc::new(Self { window, content, search, cookie, sign, text, status, note, panel, stage, ruler, images: Images::default(), model: RefCell::new(model) });
        picker.connect();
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
            if this.model.borrow_mut().pointer.replace((x, y)).is_some_and(|last| last != (x, y)) && let Some(at) = this.at(x, y) { this.select(at) }
        }));
        this.content.add_controller(pointer);
        let click = gtk4::GestureClick::new();
        click.connect_released(glib::clone!(#[weak] this, move |_, _, x, y| if let Some(at) = this.at(x, y) { this.select(at); this.act(0) }));
        this.content.add_controller(click);
        let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        wheel.connect_scroll(glib::clone!(#[weak] this, #[upgrade_or] glib::Propagation::Proceed, move |wheel, _, dy| {
            let step = if wheel.unit() == gdk::ScrollUnit::Wheel { this.model.borrow().row() + GAP } else { 1.0 };
            { let mut m = this.model.borrow_mut(); let end = m.end(); m.wheel = true; m.motion.scroll.target = (m.motion.scroll.target + dy * step).clamp(0.0, end); }
            this.moving();
            glib::Propagation::Stop
        }));
        this.panel.add_controller(wheel);
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(#[weak] this, #[upgrade_or] glib::Propagation::Proceed, move |_, key, _, state| {
            if this.key(key, state) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        }));
        this.window.add_controller(keys);
        this.window.connect_realize(glib::clone!(#[weak] this, move |window| {
            let clock = window.surface().expect("surface").frame_clock();
            clock.connect_after_paint(glib::clone!(#[weak] this, move |clock| {
                let Ok(mut m) = this.model.try_borrow_mut() else { return };
                let now = glib::monotonic_time();
                if m.asked == 0 || !m.open || now - m.asked > 800_000 { return }
                if let Some(timings) = clock.current_timings() { m.frames.push((now, timings)) }
            }));
        }));
    }

    // ---- What the session wants

    /// Returns whether the session is open now
    pub fn open(self: &Rc<Self>, id: u64, name: String, view: Option<View>, to: Sender<FromShell>, asked: i64) {
        let same = { let m = self.model.borrow(); m.open && !name.is_empty() && m.session.name == name };
        // The same key again closes it
        if same {
            self.close(Reason::Cancelled);
            let _ = to.try_send(FromShell::Closed(Closed { reason: Reason::Replaced }));
            return;
        }
        self.finish(Reason::Replaced);
        self.loud();
        {
            let mut m = self.model.borrow_mut();
            m.session = Session { id, name: name.clone(), to: Some(to.clone()), done: false };
            m.pages.clear();
            m.frames.clear();
            m.asked = asked;
            m.pointer = None;
            m.error = None;
        }
        let _ = to.try_send(FromShell::Opened(Opened { v: VERSION, features: ["list", "grid", "tiles", "prompt", "secret", "multi"].map(String::from).to_vec() }));
        self.page(view.unwrap_or_default(), true);
        server::menu_is(Some(&name));
    }

    /// Shows these rows once, almost transparent and without input. Fonts, icons and shaders are loaded then
    pub fn warm(self: &Rc<Self>, rows: Vec<Row>) {
        { let mut m = self.model.borrow_mut(); if m.open || !m.session.done { return } m.session = Session { id: u64::MAX, ..Default::default() }; m.quiet = true; }
        self.page(View { id: "warm".into(), ..Default::default() }, true);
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
        if let Some(surface) = self.window.surface() { surface.set_input_region(None) }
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
            ToShell::Clear(_) => self.model.borrow_mut().empty(),
            ToShell::Done(_) => { self.model.borrow_mut().view.busy = false; self.ready() }
            ToShell::Error(error) => { { let mut m = self.model.borrow_mut(); m.error = Some(error.text); m.view.busy = false; } self.ready() }
            ToShell::Close(_) => self.close(Reason::Picked),
        }
    }

    pub fn ended(self: &Rc<Self>, id: u64, error: Option<String>) {
        if self.model.borrow().session.id != id { return }
        match error { Some(text) => self.message(id, ToShell::Error(Failure { text })), None => self.close(Reason::Cancelled) }
    }

    fn page(self: &Rc<Self>, view: View, new: bool) {
        if new {
            let query = {
                let mut m = self.model.borrow_mut();
                let old = Saved { query: self.text.text().into(), id: m.selected.take() };
                let left = m.view.id.clone();
                m.pages.insert(left, old);
                m.empty();
                m.marked.clear();
                m.error = None;
                let saved = m.pages.remove(&view.id).unwrap_or_default();
                m.selected = view.select.clone().or(saved.id);
                m.moved = m.selected.is_some();
                m.motion.scroll.jump(0.0);
                m.still = true;
                m.changing = true;
                saved.query
            };
            self.text.set_text(&query);
            self.text.set_position(-1);
            self.model.borrow_mut().changing = false;
        } else if let Some(id) = &view.select { self.model.borrow_mut().selected = Some(id.clone()) }
        let secret = view.input == Input::Secret;
        self.text.set_visibility(!secret);
        self.text.set_input_purpose(if secret { gtk4::InputPurpose::Password } else { gtk4::InputPurpose::FreeForm });
        let rows = !matches!(view.layout, Layout::Prompt | Layout::Text);
        { let mut m = self.model.borrow_mut(); m.confirm = None; m.view = view; m.version += 1; let v = m.version; for i in &mut m.items { (i.version, i.height, i.measured) = (v, 0.0, false) } }
        // Without waiting if it takes longer anyway
        let slow = { let m = self.model.borrow(); m.view.busy && !m.open };
        if !new || !rows || slow { return self.ready() }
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
        if quiet { if let Some(surface) = self.window.surface() { surface.set_input_region(Some(&gtk4::cairo::Region::create())) } return }
        self.text.grab_focus();
        // Selects all text, which would be typed over
        self.text.set_position(-1);
    }

    // ---- What the user does

    fn tell(&self, message: FromShell) {
        let m = self.model.borrow();
        if let (Some(to), false) = (&m.session.to, m.session.done) { let _ = to.try_send(message); }
    }

    fn typed(self: &Rc<Self>) {
        let this = self;
        {
            let mut m = self.model.borrow_mut();
            if m.changing { return }
            m.confirm = None;
            m.still = true;
            if m.view.input == Input::Query && m.query_sent.is_none() {
                m.query_sent = Some(glib::timeout_add_local_once(Duration::from_millis(50), glib::clone!(#[weak] this, move || {
                    this.model.borrow_mut().query_sent = None;
                    this.send_query();
                })));
            }
            if m.view.input == Input::Filter { m.moved = false; m.selected = None; m.motion.scroll.target = 0.0 }
        }
        self.refresh();
    }
    fn send_query(&self) {
        let view = self.model.borrow().view.id.clone();
        self.tell(FromShell::Query(Text { view, text: self.text.text().into() }));
    }

    fn key(self: &Rc<Self>, key: gdk::Key, state: gdk::ModifierType) -> bool {
        use gdk::Key;
        let mods = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::SUPER_MASK);
        let ctrl = mods == gdk::ModifierType::CONTROL_MASK;
        let vi = ctrl || mods == gdk::ModifierType::ALT_MASK;
        let (columns, own) = { let m = self.model.borrow(); (m.columns() as i64, m.actions().iter().position(|a| a.key.as_deref().is_some_and(|k| is_key(k, key, mods)))) };
        if let Some(action) = own { self.act(action); return true }
        match key {
            Key::Escape => self.close(Reason::Cancelled),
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
            Key::Right if columns > 1 => self.step(1),
            Key::Left if columns > 1 => self.step(-1),
            Key::Tab => {
                let mut m = self.model.borrow_mut();
                if let (true, Some(id)) = (m.view.multi, m.selected.clone()) {
                    if !m.marked.remove(&id) { m.marked.insert(id.clone()); }
                    m.version += 1;
                    let (v, i) = (m.version, m.index.get(&id).copied());
                    if let Some(i) = i { m.items[i].version = v }
                }
                drop(m);
                self.step(1)
            }
            Key::BackSpace if self.text.text().is_empty() => {
                let view = { let m = self.model.borrow(); m.view.parent.is_some().then(|| m.view.id.clone()) };
                match view { Some(view) => self.tell(FromShell::Back(Back { view })), None => return false }
            }
            _ => return false,
        }
        true
    }

    fn enter(self: &Rc<Self>) {
        let (input, view) = { let m = self.model.borrow(); (m.view.input, m.view.id.clone()) };
        if !matches!(input, Input::Text | Input::Secret) { return self.act(0) }
        let text = self.text.text().to_string();
        if input == Input::Secret { self.model.borrow_mut().changing = true; self.text.set_text(""); self.model.borrow_mut().changing = false }
        self.tell(FromShell::Submit(Text { view, text }));
    }

    fn act(self: &Rc<Self>, number: usize) {
        let query = self.text.text().to_string();
        let pick = {
            let mut m = self.model.borrow_mut();
            let (id, action) = match (&m.selected, m.shown.is_empty(), &m.view.other) {
                (Some(id), false, _) => (id.clone(), m.actions().get(number).cloned()),
                (_, true, Some(other)) if number == 0 && !query.is_empty() => (String::new(), Some(other.clone())),
                _ => return,
            };
            let Some(action) = action else { return };
            if m.index.get(&id).is_some_and(|&i| m.items[i].row.state.contains(&State::Disabled)) { return }
            let sure = Some((id.clone(), action.id.clone()));
            if action.confirm.is_some() && m.confirm != sure { m.confirm = sure; None }
            else {
                m.confirm = None;
                let ids = if m.view.multi { m.items.iter().map(|i| &i.row.id).filter(|i| m.marked.contains(*i)).cloned().collect() } else { vec![] };
                Some(Pick { view: m.view.id.clone(), id, ids, action: action.id, query })
            }
        };
        self.refresh();
        if let Some(pick) = pick { self.tell(FromShell::Pick(pick)) }
    }

    fn step(self: &Rc<Self>, by: i64) {
        let to = {
            let m = self.model.borrow();
            let n = m.shown.len() as i64;
            if n == 0 { return }
            let at = m.position().unwrap_or(0) as i64;
            // Single steps go around, larger ones stop at the end
            if by.abs() == 1 || by.abs() == m.columns() as i64 && !(0..n).contains(&(at + by)) { (at + by).rem_euclid(n) } else { (at + by).clamp(0, n - 1) }
        };
        self.select(to as usize);
    }

    /// Moves by as much as is visible, in the same column. Rows can have different heights
    fn leaf(self: &Rc<Self>, down: bool) {
        let to = {
            let m = self.model.borrow();
            let Some(at) = m.position() else { return };
            let (from, page) = (m.places[at], m.tall() + GAP - 1.0);
            if down { m.places.iter().position(|r| r.x == from.x && r.y >= from.y + page).unwrap_or(m.places.len() - 1) }
            else { m.places.iter().rposition(|r| r.x == from.x && r.y <= from.y - page).unwrap_or(0) }
        };
        self.select(to);
    }

    fn select(self: &Rc<Self>, to: usize) {
        {
            let mut m = self.model.borrow_mut();
            let Some(&i) = m.shown.get(to) else { return };
            let id = m.items[i].row.id.clone();
            let before = m.position();
            if m.selected.as_ref() == Some(&id) && m.confirm.is_none() { return }
            (m.selected, m.moved, m.confirm, m.wheel) = (Some(id), true, None, false);
            m.still = false;
            for cell in m.cells.values() { cell.root.remove_css_class("still") }
            m.follow();
            m.turn += if Some(to) > before { 0.12 } else { -0.12 };
        }
        self.head();
        self.moving();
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
        if let Some(hold) = self.model.borrow_mut().hold.take() { hold.remove() }
        let was_open = { let mut m = self.model.borrow_mut(); m.motion.fade.target = 0.0; std::mem::replace(&mut m.open, false) };
        server::menu_is(None);
        self.model.borrow_mut().session.done = true;
        if !was_open { return self.finish(reason) }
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
        let mut m = self.model.borrow_mut();
        m.session.done = true;
        if let Some(to) = m.session.to.take() { let _ = to.try_send(FromShell::Closed(Closed { reason })); }
    }

    // ---- Drawing

    fn head(&self) {
        let m = self.model.borrow();
        let v = &m.view;
        self.text.set_placeholder_text(v.placeholder.as_deref().or(Some("Search…")));
        let icon = v.icon.as_ref().and_then(|i| i.name.as_deref().map(glyph).or(i.text.as_deref()));
        self.sign.set_text(icon.unwrap_or("󰍉"));
        for (class, on) in [("secondary", v.accent == Accent::Secondary), ("tertiary", v.accent == Accent::Tertiary), ("off", v.accent == Accent::Off)] {
            for w in [self.search.upcast_ref::<gtk4::Widget>(), self.panel.upcast_ref()] { if on { w.add_css_class(class) } else { w.remove_css_class(class) } }
        }
        if m.grid() { self.panel.add_css_class("grid") } else { self.panel.remove_css_class("grid") }
        let confirm = m.confirm.as_ref().and_then(|(_, action)| m.actions().iter().find(|a| a.id == *action)?.confirm.clone());
        if confirm.is_some() { self.status.add_css_class("confirm") } else { self.status.remove_css_class("confirm") }
        // Only what the menu itself finds worth saying. Not how many rows there are
        self.status.set_text(&confirm.or(v.status.clone()).unwrap_or_default());
        let other = v.other.as_ref().filter(|_| m.shown.is_empty() && !self.text.text().is_empty()).map(|a| a.label.as_str());
        let empty = v.empty.as_deref().filter(|_| m.items.is_empty() && !v.busy);
        let note = m.error.as_deref().or(v.text.as_deref()).or(other).or(empty);
        self.note.set_visible(note.is_some());
        self.note.set_text(note.unwrap_or_default());
        if m.error.is_some() { self.note.add_css_class("error") } else { self.note.remove_css_class("error") }
        self.panel.set_visible(!m.shown.is_empty() || note.is_some() || m.motion.height.value > 1.0);
        drop(m);
        let turn = self.model.borrow().turn;
        self.cookie.set_shape(Shape { lobes: 9, size: 64.0, depth: 0.06, turn }, true);
    }

    /// After any change of rows, view or text
    fn refresh(self: &Rc<Self>) {
        if self.model.borrow().hold.is_some() { return }
        let query = self.text.text().trim().to_lowercase();
        {
            let mut guard = self.model.borrow_mut();
            let m = &mut *guard;
            let words: Vec<&str> = if m.view.input == Input::Filter { query.split_whitespace().collect() } else { vec![] };
            let full = m.items.iter().any(|item| item.row.weight > 0.0).then_some(query.as_str());
            let mut found: Vec<(i32, usize)> = m.items.iter().enumerate().filter_map(|(i, item)| Some((score(item, &words, full)?, i))).collect();
            if !words.is_empty() && m.view.sort == Sort::Match { found.sort_by_key(|(score, _)| -score) }
            m.shown = found.into_iter().map(|(_, i)| i).collect();
            let known = m.selected.as_ref().and_then(|id| m.index.get(id)).is_some_and(|i| m.shown.contains(i));
            if !known || !m.moved { m.selected = m.shown.first().map(|&i| m.items[i].row.id.clone()) }
            let (width, inside) = m.wide();
            self.content.set_width_request(width);
            m.width = inside;
            m.wheel = false;
            m.lay_out();
            m.follow();
            self.settle(m);
            m.motion.height.target = m.places.last().map_or(0.0, |r| r.y + r.h).min(m.tall());
        }
        self.head();
        self.moving();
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
            if !animated() { let o = &mut m.motion; for s in [&mut o.fade, &mut o.height, &mut o.scroll] { s.jump(s.target) } }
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
                let mut going = [&mut o.fade, &mut o.height, &mut o.scroll].into_iter().fold(false, |on, s| s.step(dt) | on);
                for cell in m.cells.values_mut() { for s in &mut cell.off { going |= s.step(dt) } }
                if m.view.busy && m.open && animated() {
                    m.turn += dt * 1.6;
                    this.cookie.set_shape(Shape { lobes: 9, size: 64.0, depth: 0.09, turn: m.turn }, false);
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
        let kind = match m.view.layout { Layout::Tiles => Kind::Tile, Layout::Grid => Kind::Grid, _ => Kind::Row };
        // What is visible now or will be, and a row more on each side
        let (top, bottom) = (scroll.min(m.motion.scroll.target) - ROW, scroll.max(m.motion.scroll.target) + m.motion.height.target.max(height) + ROW);
        let first = m.places.partition_point(|r| r.y + r.h < top);
        let wanted: Vec<usize> = (first..m.places.len()).take_while(|&p| m.places[p].y < bottom).collect();
        let ids: HashSet<&str> = wanted.iter().map(|&p| m.items[m.shown[p]].row.id.as_str()).collect();
        let gone: Vec<String> = m.cells.iter().filter(|(id, c)| !ids.contains(id.as_str()) || c.kind != kind).map(|(id, _)| id.clone()).collect();
        for id in gone { let cell = m.cells.remove(&id).expect("cell"); cell.root.set_visible(false); m.spare.push(cell) }
        let (columns, all) = (m.columns(), m.places.len());
        let mut places = Vec::with_capacity(wanted.len());
        for p in wanted {
            let (item, at) = (&m.items[m.shown[p]], m.places[p]);
            let id = &item.row.id;
            let on = m.selected.as_ref() == Some(id);
            let fresh = !m.cells.contains_key(id);
            if fresh {
                let cell = match m.spare.iter().position(|c| c.kind == kind) { Some(i) => m.spare.swap_remove(i), None => { let c = RowCell::new(kind); self.stage.add(&c.root); c } };
                m.cells.insert(id.clone(), cell);
            }
            let cell = m.cells.get_mut(id).expect("cell");
            if fresh || m.still { cell.root.add_css_class("still") }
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
            if fresh || cell.version != item.version { cell.version = item.version; cell.bind(&item.row, m.view.lines, columns > 1, m.marked.contains(id), &self.images) }
            if fresh || cell.root.has_css_class("selected") != on { cell.select(on, !fresh && !m.still) }
            for (class, on) in [("tl", p == 0), ("tr", p + 1 == columns.min(all)), ("bl", p == (all - 1) / columns * columns), ("br", p + 1 == all)] {
                if cell.root.has_css_class(class) != on { if on { cell.root.add_css_class(class) } else { cell.root.remove_css_class(class) } }
            }
            places.push((cell.root.clone().upcast(), Rect { x: at.x + cell.off[0].value, y: at.y + cell.off[1].value, ..at }));
        }
        self.stage.place(scroll, places);
        self.stage.resize(m.wide().1 as i32, height.round() as i32);
        self.content.set_opacity(m.motion.fade.value.clamp(0.0, 1.0));
        let hide = m.session.done && !m.open && m.motion.fade.value < 0.01 && self.window.is_visible();
        if hide {
            // Nothing of what was shown stays
            m.items.clear();
            m.index.clear();
            m.shown.clear();
            m.places.clear();
            m.selected = None;
            let cells: Vec<RowCell> = m.cells.drain().map(|(_, c)| c).collect();
            for cell in cells { cell.root.set_visible(false); cell.bind(&Row::default(), 1, false, false, &self.images); m.spare.push(cell) }
            // Enough of each kind for the next window
            let mut kept = HashMap::new();
            m.spare.retain(|c| { let n = kept.entry(c.kind).or_insert(0); *n += 1; *n <= if c.kind == Kind::Grid { 100 } else { 24 } });
            m.changing = true;
            self.images.clear();
        }
        let ends = hide.then(|| m.motion.fade.jump(0.0));
        drop(guard);
        if ends.is_some() { self.stage.place(0.0, vec![]); self.text.set_text(""); self.model.borrow_mut().changing = false; self.window.set_visible(false) }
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

impl Model {
    fn columns(&self) -> usize { match self.view.layout { Layout::Grid if self.view.columns == 0 => 10, _ if self.view.columns > 0 => self.view.columns.into(), _ => 1 } }

    fn put(&mut self, row: Row) {
        self.version += 1;
        let lower = |t: &Option<String>| t.as_deref().unwrap_or_default().to_lowercase();
        let item = Item { title: row.title.to_lowercase(), more: format!("{} {} {}", lower(&row.subtitle), lower(&row.hint), lower(&row.keywords)), height: 0.0, measured: false, version: self.version, row };
        match self.index.get(&item.row.id) {
            Some(&i) => self.items[i] = item,
            None => { self.index.insert(item.row.id.clone(), self.items.len()); self.items.push(item) }
        }
    }
    /// `shown` and `places` are about the items, and a frame can come before there are new ones
    fn empty(&mut self) { self.items.clear(); self.index.clear(); self.shown.clear(); self.places.clear() }
    fn reindex(&mut self) { self.index = self.items.iter().enumerate().map(|(i, item)| (item.row.id.clone(), i)).collect() }

    fn actions(&self) -> Vec<Action> {
        let row = self.selected.as_ref().and_then(|id| self.index.get(id)).map(|&i| &self.items[i].row.actions).filter(|a| !a.is_empty());
        let all = row.unwrap_or(&self.view.actions);
        if all.is_empty() { vec![Action::new("open", "Open")] } else { all.clone() }
    }
    fn position(&self) -> Option<usize> { let i = *self.index.get(self.selected.as_ref()?)?; self.shown.iter().position(|&s| s == i) }

    /// The row that is selected when the selected one is among those that go
    fn neighbour(&self, gone: &[String]) -> Option<String> {
        let at = self.position().filter(|_| self.selected.as_ref().is_some_and(|s| gone.contains(s)))?;
        let id = |&i: &usize| Some(&self.items[i].row.id).filter(|id| !gone.contains(id)).cloned();
        self.shown[at..].iter().find_map(id).or_else(|| self.shown[..at].iter().rev().find_map(id))
    }

    fn cell_width(&self) -> f64 { let c = self.columns() as f64; ((self.width - GAP * (c - 1.0)) / c).floor() }
    fn text_width(&self, item: usize) -> f64 { self.cell_width() - 56.0 - if self.items[item].row.icon.is_some() { 72.0 } else { 0.0 } }

    fn lay_out(&mut self) {
        let (columns, w) = (self.columns(), self.cell_width());
        let lines = self.view.lines;
        let (mut y, mut places) = (0.0, Vec::with_capacity(self.shown.len()));
        for group in self.shown.chunks(columns) {
            let mut h: f64 = 0.0;
            for &i in group {
                let text = self.text_width(i);
                let item = &mut self.items[i];
                if item.height == 0.0 {
                    item.measured = item.row.image.is_some();
                    item.height = match self.view.layout {
                        Layout::Tiles => 178.0,
                        Layout::Grid => CELL,
                        _ if item.row.image.is_some() => IMAGE as f64 + 28.0 + if item.row.title.is_empty() { 0.0 } else { 34.0 },
                        _ if lines > 1 => {
                            let lines = item.row.title.lines().map(|l| (l.chars().count() as f64 * 9.0 / text).ceil().max(1.0)).sum::<f64>().min(lines.into());
                            (lines * 23.0 + 28.0).max(64.0)
                        }
                        _ => ROW,
                    };
                }
                h = h.max(item.height);
            }
            for n in 0..group.len() { places.push(Rect { x: n as f64 * (w + GAP), y, w, h }) }
            y += h + GAP;
        }
        self.places = places;
    }

    fn grid(&self) -> bool { self.view.layout == Layout::Grid }
    /// Of the window, and of what is inside of the panel. The style sheet has the padding between them
    fn wide(&self) -> (i32, f64) {
        if self.grid() { (836, 796.0) } else { let w = if self.view.lines > 1 { WIDE } else { 760 }; (w, w as f64 - 2.0 * PAD) }
    }
    fn row(&self) -> f64 { if self.grid() { CELL } else { ROW } }
    fn tall(&self) -> f64 { ROWS * (self.row() + GAP) - GAP }
    fn end(&self) -> f64 { (self.places.last().map_or(0.0, |r| r.y + r.h) - self.tall()).max(0.0) }

    /// Keeps the selected row in view, with something of its neighbours
    fn follow(&mut self) {
        let end = self.end();
        let Some(r) = self.position().and_then(|p| self.places.get(p)).copied() else { return };
        let tall = self.tall();
        // A grid only ever shows whole rows
        let near = if self.grid() { 0.0 } else { 40.0f64.min((tall - r.h).max(0.0) / 2.0) };
        self.motion.scroll.target = self.motion.scroll.target.max(r.y + r.h + near - tall).min((r.y - near).max(0.0)).clamp(0.0, end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The titles in the order for `query`, each with its weight
    fn found(query: &str, rows: &[(&'static str, f64)]) -> Vec<&'static str> {
        let words: Vec<&str> = query.split_whitespace().collect();
        let full = rows.iter().any(|(_, weight)| *weight > 0.0).then_some(query);
        let mut found: Vec<_> = rows.iter().filter_map(|&(title, weight)| {
            let item = Item { row: Row { weight, ..Row::new(title, title) }, title: title.to_lowercase(), more: "tool".into(), height: 0.0, measured: false, version: 0 };
            Some((score(&item, &words, full)?, title))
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
