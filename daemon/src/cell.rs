//! The widgets of one row. They are used again for other rows.
use crate::{blob::{Blob, Shape}, meter::{Meter, MeterKind, Ring, Signal}, photo::Photo, spring::*, stage::Rect, steps::Steps};
use gtk4::{Widget, gdk, gdk_pixbuf, gio, glib, graphene, prelude::*};
use protocol::{Form, Icon, Row, Slider, State};
use std::{cell::{OnceCell, RefCell}, collections::HashMap, path::{Path, PathBuf}, sync::LazyLock};

pub fn glyph(name: &str) -> &'static str {
    static GLYPHS: LazyLock<HashMap<String, String>> = LazyLock::new(|| serde_json::from_str(include_str!("icons.json")).expect("icons"));
    GLYPHS.get(name).map_or("󰋖", String::as_str)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Row, Tile, Grid,
    /// A tile that is a picture with its title below
    Picture,
    /// A tile with a large value, such as `45 %`
    Card,
    /// A large square that becomes a cookie
    Button,
    /// One of two answers, half as wide as the window
    Answer,
}

/// How a row is drawn, besides what is in it
#[derive(Clone, Copy, Default)]
pub struct Look {
    pub lines: u8,
    /// The hint is below the title, as there are several columns
    pub below: bool,
    pub marked: bool,
    /// The cell had this row before, so a level goes from the last one to the next
    pub moves: bool,
    /// Its slider follows the pointer without a delay
    pub held: bool,
    /// Of the picture of a tile
    pub picture: (i32, i32),
}

pub struct Cell {
    pub root: gtk4::Box,
    pub kind: Kind,
    pub at: Rect,
    /// How far it still is from there
    pub off: [Spring; 2],
    pub version: u64,
    /// It has a spinner that turns
    pub busy: bool,
    sign: gtk4::Label,
    /// What only a row or tile has. A grid has many cells, so they are nothing but the sign
    more: Option<More>,
}

struct More {
    blob: Blob,
    icon: gtk4::Image,
    mark: gtk4::Overlay,
    texts: gtk4::Box,
    title: gtk4::Label,
    subtitle: gtk4::Label,
    hint: gtk4::Label,
    /// Always of the same size, whatever is in the file
    frame: gtk4::Overlay,
    /// Around that of a tile
    leaf: Option<Photo>,
    picture: gtk4::Picture,
    /// Of a card
    value: Option<gtk4::Label>,
    /// Only made for the first row that needs one
    pin: OnceCell<gtk4::Label>,
    steps: OnceCell<Steps>,
    /// What is below the title, with the steps at its end
    second: gtk4::Box,
    spinner: OnceCell<Blob>,
    /// Around the icon, in its place, and at the end of the row
    ring: OnceCell<Ring>,
    signal: OnceCell<Signal>,
    end: OnceCell<Signal>,
    ringed: std::cell::Cell<bool>,
    slider: OnceCell<Meter>,
    line: OnceCell<Meter>,
}

/// Beside the track of a slider: its name, and room for `100%`
const NAME: i32 = 176;
const VALUE: i32 = 58;
const SPINNER: Shape = Shape { lobes: 5, size: 16.0, depth: 0.14, turn: 0.0 };

/// Puts something after a label, wherever that is
fn beside(label: &gtk4::Label, what: &impl IsA<gtk4::Widget>) {
    let parent = label.parent().and_downcast::<gtk4::Box>().expect("a box");
    let pair = gtk4::Box::builder().spacing(8).halign(label.halign()).build();
    parent.insert_child_after(&pair, Some(label));
    parent.remove(label);
    label.set_halign(gtk4::Align::Fill);
    pair.append(label);
    pair.append(what);
}

fn label(class: &str, parent: &gtk4::Box) -> gtk4::Label {
    let label = gtk4::Label::builder().css_classes([class]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build();
    parent.append(&label);
    label
}

impl Cell {
    pub fn new(kind: Kind) -> Self {
        let (tile, small, button) = (kind == Kind::Tile, matches!(kind, Kind::Picture | Kind::Card), matches!(kind, Kind::Button | Kind::Answer));
        let root = gtk4::Box::builder().css_classes([match kind { Kind::Row => "row", Kind::Tile => "tile", Kind::Grid => "cell", Kind::Picture => "picture", Kind::Card => "card", Kind::Button => "button", Kind::Answer => "answer" }]).build();
        root.set_orientation(if tile || small || button { gtk4::Orientation::Vertical } else { gtk4::Orientation::Horizontal });
        let sign = gtk4::Label::builder().css_classes(["sign"]).build();
        let still = Spring::new(0.0, motion().default);
        if kind == Kind::Grid {
            sign.set_hexpand(true);
            root.append(&sign);
            return Self { root, kind, at: Rect::default(), off: [still; 2], version: u64::MAX, busy: false, sign, more: None };
        }
        let blob = Blob::new(Self::shape(kind, false, false));
        let icon = gtk4::Image::builder().pixel_size(match kind { Kind::Card => 24, Kind::Button => 64, Kind::Answer => 48, _ => 32 }).build();
        let mark = gtk4::Overlay::builder().css_classes(["mark"]).valign(gtk4::Align::Center).halign(gtk4::Align::Center).build();
        // Behind all of a button, and only behind the icon of the others
        if button { mark.set_child(Some(&gtk4::Box::default())) } else { mark.set_child(Some(&blob)) }
        mark.add_overlay(&icon);
        mark.add_overlay(&sign);
        blob.set_visible(!small);
        // Nothing else says how large it is then, and it would hang down from its middle
        if kind == Kind::Picture || button { mark.set_measure_overlay(&sign, true); mark.set_measure_overlay(&icon, true) }
        let value = (kind == Kind::Card).then(|| {
            // Without a fixed place for the icon, a long value would move it out
            let top = gtk4::Box::builder().spacing(8).build();
            let value = label("value", &top);
            value.set_hexpand(true);
            top.append(&mark);
            mark.set_valign(gtk4::Align::Start);
            root.append(&top);
            value
        });
        if !small && !button { root.append(&mark) }
        // A picture on its own takes as much height as its shape wants, not what was asked for. On top of a box it has no say
        let frame = gtk4::Overlay::builder().css_classes(["photo"]).child(&gtk4::Box::default()).overflow(gtk4::Overflow::Hidden).valign(gtk4::Align::Center).visible(false).build();
        if kind == Kind::Picture {
            // Until the picture is there
            frame.add_overlay(&mark);
        } else {
            frame.set_margin_start(AROUND);
            frame.set_margin_end(20);
            frame.set_size_request(WIDTH, HEIGHT);
        }
        let picture = gtk4::Picture::builder().content_fit(gtk4::ContentFit::Cover).build();
        frame.add_overlay(&picture);
        let leaf = (kind == Kind::Picture).then(|| {
            let leaf = Photo::new(&frame);
            for side in [Widget::set_margin_start, Widget::set_margin_end, Widget::set_margin_top] { side(leaf.upcast_ref(), INSIDE) }
            root.append(&leaf);
            leaf
        });
        if leaf.is_none() && !button { root.append(&frame) }
        let texts = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).valign(gtk4::Align::Center).hexpand(true).build();
        if button {
            texts.append(&mark);
            let whole = gtk4::Overlay::builder().vexpand(true).build();
            if kind == Kind::Button { whole.set_child(Some(&blob)) } else { whole.set_child(Some(&gtk4::Box::default())) }
            whole.add_overlay(&texts);
            root.append(&whole);
        } else { root.append(&texts) }
        let title = label("title", &texts);
        let second = gtk4::Box::builder().spacing(10).build();
        texts.append(&second);
        let subtitle = label("subtitle", &second);
        if tile || button || kind == Kind::Picture { second.set_halign(gtk4::Align::Center) } else { subtitle.set_hexpand(true) }
        let hint = label("hint", if tile || button { &texts } else { &root });
        if tile || button || kind == Kind::Picture {
            for l in [&title, &subtitle, &hint] { l.set_halign(gtk4::Align::Center) }
            title.set_justify(gtk4::Justification::Center);
            root.set_valign(gtk4::Align::Fill);
        }
        Self {
            root, kind, at: Rect::default(), off: [still; 2], version: u64::MAX, sign, busy: false,
            more: Some(More {
                blob, icon, mark, texts, title, subtitle, hint, frame, leaf, picture, value,
                pin: OnceCell::new(), steps: OnceCell::new(), second, spinner: OnceCell::new(), ring: OnceCell::new(), signal: OnceCell::new(),
                end: OnceCell::new(), ringed: Default::default(), slider: OnceCell::new(), line: OnceCell::new(),
            }),
        }
    }

    fn shape(kind: Kind, on: bool, ringed: bool) -> Shape {
        // As large as the button. One that is not selected is a square of the style sheet
        if kind == Kind::Button { return Shape { lobes: 12, size: if on { BUTTON } else { BUTTON * 0.8 }, depth: if on { 0.0415 } else { 0.0 }, turn: 0.0 } }
        let size = if kind == Kind::Tile { 72.0 } else { 52.0 };
        // A ring of 4 px and as much space, in the room that the shape has
        if ringed { return Shape { lobes: 7, size: size - 8.0, depth: if on { 0.06 } else { 0.0 }, turn: if on { 0.0 } else { -0.2 } } }
        if on { Shape { lobes: 7, size: size + 4.0, depth: 0.07, turn: 0.0 } } else { Shape { lobes: 7, size, depth: 0.0, turn: -0.2 } }
    }

    /// Where its value can be moved, if it has one
    pub fn slider(&self) -> Option<&Meter> { self.more.as_ref()?.slider.get().filter(|slider| slider.get_visible()) }

    /// The value on its own, which moves more often than anything else changes
    fn slide(&self, more: &More, row: &Row, held: bool) {
        let fresh = more.slider.get().is_none_or(|slider| !slider.get_visible());
        let Some(value) = &row.slider else {
            if fresh { return }
            if let Some(slider) = more.slider.get() { slider.set_visible(false) }
            self.root.remove_css_class("slides");
            if self.kind == Kind::Card { return }
            more.texts.set_hexpand(true);
            more.texts.set_size_request(-1, -1);
            more.title.set_max_width_chars(-1);
            more.hint.set_size_request(-1, -1);
            more.hint.set_xalign(0.5);
            return;
        };
        let slider = more.slider.get_or_init(|| {
            let slider = Meter::new(if self.kind == Kind::Card { MeterKind::Fill } else { MeterKind::Slider });
            if self.kind == Kind::Card {
                slider.set_hexpand(true);
                slider.set_vexpand(true);
                slider.set_valign(gtk4::Align::End);
                slider.set_margin_top(6);
                slider.set_margin_bottom(12);
                self.root.append(&slider);
            } else {
                slider.set_hexpand(true);
                slider.set_valign(gtk4::Align::Center);
                slider.set_cursor_from_name(Some("ew-resize"));
                self.root.insert_child_after(&slider, Some(&more.texts));
            }
            slider
        });
        slider.set(value.part(), !fresh && !held);
        if !fresh { return }
        slider.set_visible(true);
        self.root.add_css_class("slides");
        if self.kind == Kind::Card { return }
        // The same for all rows, so the tracks begin and end below each other
        more.texts.set_hexpand(false);
        more.texts.set_size_request(NAME, -1);
        more.title.set_max_width_chars(1);
        more.hint.set_size_request(VALUE, -1);
        more.hint.set_xalign(1.0);
    }

    pub fn select(&self, on: bool, animate: bool) {
        if on { self.root.add_css_class("selected") } else { self.root.remove_css_class("selected") }
        if let Some(more) = &self.more {
            more.blob.set_shape(Self::shape(self.kind, on, more.ringed.get()), animate);
            if let Some(leaf) = &more.leaf { leaf.select(on, animate) }
        }
    }

    /// Every second picture is a leaf that points the other way
    pub fn turned(&self, turned: bool) {
        let Some(leaf) = self.more.as_ref().and_then(|more| more.leaf.as_ref()) else { return };
        if turned { self.root.add_css_class("turned") } else { self.root.remove_css_class("turned") }
        leaf.set_turned(turned);
    }

    /// Turns the spinner or running steps of a row that is busy
    pub fn turn(&self, turn: f64) {
        let Some(more) = &self.more else { return };
        if let Some(spinner) = more.spinner.get() { spinner.set_shape(Shape { turn, ..SPINNER }, false) }
        if let Some(steps) = more.steps.get() { steps.turn(turn) }
    }

    pub fn bind(&mut self, row: &Row, look: Look, images: &Images) {
        let Look { lines, below, marked, moves, held, .. } = look;
        let has = |state: State| row.state.contains(&state);
        let busy = has(State::Busy);
        let text = |label: &gtk4::Label, text: Option<&str>| { label.set_visible(text.is_some_and(|t| !t.is_empty())); label.set_text(text.unwrap_or_default()) };
        for (class, on) in [("active", has(State::Active)), ("urgent", has(State::Urgent)), ("disabled", has(State::Disabled)), ("quiet", has(State::Quiet)), ("marked", marked)] {
            if on { self.root.add_css_class(class) } else { self.root.remove_css_class(class) }
        }
        let none = Icon::default();
        let icon = row.icon.as_ref().unwrap_or(&none);
        let level = icon.level.as_ref();
        text(&self.sign, icon.name.as_deref().map(glyph).or(icon.text.as_deref()).filter(|_| level.is_none_or(|l| l.form == Form::Ring) || self.more.is_none()));
        // Such as `EN`, which are as wide as the shape behind them
        if icon.text.as_ref().is_some_and(|t| t.len() > 1 && t.is_ascii()) { self.sign.add_css_class("letters") } else { self.sign.remove_css_class("letters") }
        let Some(more) = &self.more else { return };
        let image = row.image.as_ref().filter(|_| matches!(self.kind, Kind::Row | Kind::Picture));
        // No more text than fits beside the picture
        let lines = if image.is_some() && self.kind == Kind::Row { lines.min(LINES) } else { lines };
        let several = lines > 1;
        more.title.set_wrap(several);
        more.title.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        more.title.set_lines(if several { lines.into() } else { -1 });
        more.title.set_single_line_mode(!several);
        if several { more.title.add_css_class("long") } else { more.title.remove_css_class("long") }
        text(&more.title, Some(&row.title));
        let below = below && self.kind == Kind::Row;
        let slider = row.slider.as_ref().filter(|_| matches!(self.kind, Kind::Row | Kind::Card)).map(Slider::text);
        self.slide(more, row, held);
        let (subtitle, hint) = match self.kind {
            Kind::Picture => (None, None),
            Kind::Card => (row.subtitle.as_deref(), None),
            Kind::Row if slider.is_some() => (row.subtitle.as_deref(), slider.as_deref()),
            // A list has no large values
            _ => (row.subtitle.as_deref(), row.hint.as_deref().or(row.value.as_deref())),
        };
        text(&more.subtitle, if below { hint.or(subtitle) } else { subtitle });
        text(&more.hint, hint.filter(|_| !below));
        if let Some(value) = &more.value { text(value, slider.as_deref().or(row.value.as_deref())) }
        if let Some(part) = row.progress.filter(|_| self.kind == Kind::Row) {
            let fresh = more.line.get().is_none_or(|line| !line.get_visible());
            let line = more.line.get_or_init(|| { let line = Meter::new(MeterKind::Line); more.texts.append(&line); line });
            line.set_visible(true);
            line.set(part, !fresh);
        } else if let Some(line) = more.line.get() { line.set_visible(false) }
        if has(State::Pinned) { more.pin.get_or_init(|| { let pin = gtk4::Label::builder().label(glyph("pin")).css_classes(["pin"]).build(); beside(&more.title, &pin); pin }); }
        if let Some(pin) = more.pin.get() { pin.set_visible(has(State::Pinned)) }
        if !row.steps.is_empty() { more.steps.get_or_init(|| { let steps = Steps::new(); more.second.append(&steps.root); steps }); }
        if let Some(steps) = more.steps.get() { steps.set(&row.steps, moves) }
        self.busy = busy || more.steps.get().is_some_and(Steps::running);
        more.second.set_visible(more.subtitle.get_visible() || !row.steps.is_empty());
        if busy {
            more.spinner.get_or_init(|| {
                let spinner = Blob::new(SPINNER);
                spinner.set_size_request(16, 16);
                spinner.set_valign(gtk4::Align::Center);
                spinner.add_css_class("spinner");
                match self.kind {
                    Kind::Tile | Kind::Button | Kind::Answer => beside(&more.hint, &spinner),
                    // In the place of the icon
                    Kind::Card => more.mark.parent().and_downcast::<gtk4::Box>().expect("a box").append(&spinner),
                    Kind::Picture => { spinner.set_halign(gtk4::Align::Center); more.frame.add_overlay(&spinner) }
                    _ => { spinner.set_margin_start(12); self.root.append(&spinner) }
                }
                spinner
            });
        }
        if let Some(spinner) = more.spinner.get() { spinner.set_visible(busy) }
        more.mark.set_visible(row.icon.is_some() && match self.kind { Kind::Picture => image.is_none() && !busy, Kind::Card => !busy, _ => true });
        let side = if self.kind == Kind::Tile { 84 } else { 60 };
        if !matches!(self.kind, Kind::Button | Kind::Answer) { more.blob.set_size_request(side, side) }
        let ringed = level.is_some_and(|l| l.form == Form::Ring) && matches!(self.kind, Kind::Row | Kind::Tile);
        if ringed { more.ring.get_or_init(|| Ring::new(&more.mark)); }
        if let Some(ring) = more.ring.get() { ring.show(level.filter(|_| ringed), moves) }
        if more.ringed.replace(ringed) != ringed { more.blob.set_shape(Self::shape(self.kind, self.root.has_css_class("selected"), ringed), moves) }
        if ringed { more.mark.add_css_class("ringed") } else { more.mark.remove_css_class("ringed") }
        if level.is_some_and(|l| l.form == Form::Signal) { more.signal.get_or_init(|| { let signal = Signal::new(32); more.mark.add_overlay(&signal.root); signal }); }
        if let Some(signal) = more.signal.get() { signal.show(level, moves) }
        if row.level.is_some() && self.kind == Kind::Row { more.end.get_or_init(|| { let signal = Signal::new(24); signal.root.set_margin_start(12); self.root.append(&signal.root); signal }); }
        if let Some(end) = more.end.get() { end.show(row.level.as_ref(), moves) }
        let color = |c: &String| Some(c).filter(|c| c.starts_with('#')).and_then(|c| gdk::RGBA::parse(c).ok());
        more.blob.set_fill(icon.color.as_ref().or(icon.colors.first()).and_then(color));
        let colors: Vec<_> = icon.colors.iter().filter_map(color).collect();
        let light = colors.iter().map(|c| 0.21 * c.red() + 0.72 * c.green() + 0.07 * c.blue()).sum::<f32>() / colors.len().max(1) as f32;
        for (class, on) in [("bright", !colors.is_empty() && light > 0.5), ("deep", !colors.is_empty() && light <= 0.5)] { if on { self.root.add_css_class(class) } else { self.root.remove_css_class(class) } }
        more.blob.set_colors(colors);
        more.icon.set_visible(icon.app.is_some() || icon.path.is_some());
        if let Some(app) = &icon.app { match gio::Icon::for_string(app) { Ok(i) => more.icon.set_from_gicon(&i), Err(_) => more.icon.set_icon_name(Some("application-x-executable")) } }
        if let Some(path) = &icon.path { more.icon.set_from_file(Some(path)) }
        if self.kind == Kind::Picture {
            more.frame.set_size_request(look.picture.0, look.picture.1);
            more.frame.set_visible(true);
            return match image { Some(path) => images.show(path, &more.picture, Some(look.picture)), None => draw(&more.picture, None) }
        }
        if image.is_some() { self.root.add_css_class("pictured") } else { self.root.remove_css_class("pictured") }
        more.frame.set_visible(image.is_some());
        match image { Some(path) => images.show(path, &more.picture, None), None => more.picture.set_paintable(gdk::Paintable::NONE) }
    }
}

/// Out of the window with it, so the widgets go too
impl Drop for Cell { fn drop(&mut self) { self.root.unparent() } }

/// Between a picture and the edge of its row, on all sides. The style sheet has the corners that go with it
pub const AROUND: i32 = 8;
/// The same for a tile that is a picture
pub const INSIDE: i32 = 6;
/// Both sides of a button
pub const BUTTON: f64 = 200.0;

/// Of the frame of a picture. The text is beside it
const WIDTH: i32 = 200;
pub const HEIGHT: i32 = 124;
/// Lines of text that fit there
const LINES: u8 = 3;
/// How much of the frame a long picture fills at least in its short direction
const FILL: f64 = 0.5;
/// Around a picture with transparent parts
const INSET: f64 = 12.0;

/// What is behind a picture that does not fill its frame. One with transparent parts needs the opposite of its own color
#[derive(Clone, Copy, PartialEq)]
enum Behind { Nothing, Plain, Light, Dark }

/// A picture where it belongs in the frame, with twice the pixels for displays with a scale
struct Fitted { picture: gdk_pixbuf::Pixbuf, at: [f64; 4], behind: Behind }

impl Fitted {
    /// All of the frame, for the tiles. What is left over is cut on both sides
    fn filled(file: PathBuf, (width, height): (i32, i32)) -> Option<Self> {
        let (_, w, h) = gdk_pixbuf::Pixbuf::file_info(&file)?;
        let (wide, tall) = (f64::from(width * 2), f64::from(height * 2));
        let scale = (wide / w as f64).max(tall / h as f64).min(1.0);
        let side = |of: i32| ((of as f64 * scale).round() as i32).max(1);
        let picture = gdk_pixbuf::Pixbuf::from_file_at_scale(file, side(w), side(h), false).ok()?;
        // Of the same shape as the frame, also if the picture is smaller than it
        let (w, h) = (picture.width() as f64, picture.height() as f64);
        let part = (w / wide).min(h / tall);
        let (cut_w, cut_h) = ((wide * part).round().clamp(1.0, w), (tall * part).round().clamp(1.0, h));
        let picture = picture.new_subpixbuf(((w - cut_w) / 2.0) as i32, ((h - cut_h) / 2.0) as i32, cut_w as i32, cut_h as i32).copy()?;
        Some(Self { picture, at: [0.0, 0.0, width.into(), height.into()], behind: Behind::Nothing })
    }

    fn new(file: PathBuf) -> Option<Self> {
        let (_, w, h) = gdk_pixbuf::Pixbuf::file_info(&file)?;
        let (width, height) = (f64::from(WIDTH), f64::from(HEIGHT));
        let (w, h) = (w as f64, h as f64);
        // Never larger than it is
        let cover = (width / w).max(height / h);
        let whole = (width / w).min(height / h);
        // Nearly the same shape: better without the edges than with thin bars
        let scale = if cover < whole * 1.25 { cover } else { whole.max(cover * FILL) }.min(1.0);
        let pixels = |side: f64, scale: f64| ((side * (scale * 2.0).min(1.0)).round() as i32).max(1);
        let picture = gdk_pixbuf::Pixbuf::from_file_at_scale(file, pixels(w, scale), pixels(h, scale), false).ok()?;
        let behind = Self::behind(&picture);
        if behind != Behind::Plain {
            // A logo or an icon, never cut
            let scale = ((width - 2.0 * INSET) / w).min((height - 2.0 * INSET) / h).min(1.0);
            let picture = picture.scale_simple(pixels(w, scale).min(picture.width()), pixels(h, scale).min(picture.height()), gdk_pixbuf::InterpType::Bilinear)?;
            return Some(Self { picture, at: [(width - w * scale) / 2.0, (height - h * scale) / 2.0, w * scale, h * scale], behind });
        }
        // The middle, only a long strip is most likely text, which starts on the left
        let (w, h) = (w * scale, h * scale);
        let (cut_x, cut_y) = (if w > width * 2.0 { 0.0 } else { (w - width).max(0.0) / 2.0 }, (h - height).max(0.0) / 2.0);
        let (seen_w, seen_h) = (w.min(width), h.min(height));
        let (px, py) = (picture.width() as f64 / w, picture.height() as f64 / h);
        let part = |from: f64, size: f64, per: f64, all: i32| { let from = ((from * per) as i32).min(all - 1); (from, ((size * per).round() as i32).clamp(1, all - from)) };
        let ((x, pw), (y, ph)) = (part(cut_x, seen_w, px, picture.width()), part(cut_y, seen_h, py, picture.height()));
        let picture = picture.new_subpixbuf(x, y, pw, ph).copy()?;
        let behind = if seen_w + 1.0 > width && seen_h + 1.0 > height { Behind::Nothing } else { behind };
        Some(Self { picture, at: [(width - seen_w) / 2.0, (height - seen_h) / 2.0, seen_w, seen_h], behind })
    }

    /// The round corners of a window do not count as transparent
    fn behind(picture: &gdk_pixbuf::Pixbuf) -> Behind {
        if !picture.has_alpha() { return Behind::Plain }
        let (bytes, stride, width) = (picture.read_pixel_bytes(), picture.rowstride() as usize, picture.width() as usize * 4);
        let (mut all, mut solid, mut light) = (0u64, 0u64, 0u64);
        for p in bytes.chunks(stride).flat_map(|line| line[..width].as_chunks::<4>().0) {
            let [r, g, b, a] = [p[0], p[1], p[2], p[3]].map(u64::from);
            all += 255;
            solid += a;
            light += (r * 54 + g * 183 + b * 19) / 256 * a / 255;
        }
        if solid * 20 > all * 19 { Behind::Plain } else if light * 10 > solid * 6 { Behind::Dark } else { Behind::Light }
    }
}

type Waiting = Vec<glib::WeakRef<gtk4::Picture>>;
type Drawn = Option<(gdk::Paintable, Behind)>;
enum Loaded { Waiting(Waiting), Ready(Drawn) }

fn draw(to: &gtk4::Picture, drawn: Option<&(gdk::Paintable, Behind)>) {
    to.set_paintable(drawn.map(|(picture, _)| picture));
    let Some(frame) = to.parent() else { return };
    // A color under a picture that covers it would be a thin line around its corners
    frame.set_css_classes(match drawn { Some((_, Behind::Nothing)) => &["photo", "filled"], Some((_, Behind::Light)) => &["photo", "light"], Some((_, Behind::Dark)) => &["photo", "dark"], _ => &["photo"] });
}

/// Scaled down in threads. Only for as long as the window is open
type ImageKey = (PathBuf, Option<(i32, i32)>);
#[derive(Default, Clone)]
pub struct Images(std::rc::Rc<RefCell<HashMap<ImageKey, Loaded>>>);

impl Images {
    pub fn clear(&self) { self.0.borrow_mut().clear() }
    pub fn show(&self, path: &Path, to: &gtk4::Picture, tile: Option<(i32, i32)>) {
        to.set_widget_name(&path.to_string_lossy());
        // The same file can be there in two sizes, in a row and beside the list
        let key = (path.to_path_buf(), tile);
        match self.0.borrow_mut().get_mut(&key) {
            Some(Loaded::Ready(drawn)) => return draw(to, drawn.as_ref()),
            Some(Loaded::Waiting(all)) => { draw(to, None); return all.push(to.downgrade()) }
            None => draw(to, None),
        }
        self.0.borrow_mut().insert(key, Loaded::Waiting(vec![to.downgrade()]));
        let (this, path, frame) = (self.clone(), path.to_path_buf(), tile.unwrap_or((WIDTH, HEIGHT)));
        glib::spawn_future_local(async move {
            let file = path.clone();
            // The texture is made from plain bytes, a Pixbuf cannot leave its thread
            let data = gio::spawn_blocking(move || {
                let Fitted { picture: p, at, behind } = match tile { Some(frame) => Fitted::filled(file, frame)?, None => Fitted::new(file)? };
                Some((p.width(), p.height(), p.has_alpha(), p.rowstride() as usize, p.read_pixel_bytes(), at, behind))
            }).await.ok().flatten();
            let drawn = data.and_then(|(w, h, alpha, stride, bytes, [x, y, width, height], behind)| {
                let format = if alpha { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
                let texture = gdk::MemoryTexture::new(w, h, format, &bytes, stride);
                let snapshot = gtk4::Snapshot::new();
                snapshot.append_texture(&texture, &graphene::Rect::new(x as f32, y as f32, width as f32, height as f32));
                Some((snapshot.to_paintable(Some(&graphene::Size::new(frame.0 as f32, frame.1 as f32)))?, behind))
            });
            let Some(entry) = this.0.borrow_mut().insert((path.clone(), tile), Loaded::Ready(drawn.clone())) else { this.0.borrow_mut().remove(&(path, tile)); return };
            if let Loaded::Waiting(all) = entry {
                // One that shows another row by now has another name
                for to in all.iter().filter_map(|w| w.upgrade()).filter(|to| *to.widget_name() == *path.to_string_lossy()) { draw(&to, drawn.as_ref()) }
            }
        });
    }
}
