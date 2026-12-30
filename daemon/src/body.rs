//! The block of a page that is there to be read: a result, or what the page is about.
use crate::{blob::{Blob, Shape}, cell::{Images, glyph}, chart::Chart, markdown, meter::{Line, Meter, MeterKind, Ring, Signal}, pane::theme_version};
use gtk4::{glib, graphene, gsk, pango::{self, EllipsizeMode, WrapMode}, prelude::*, subclass::prelude::*};
use protocol::{Form, Level, Link, Mark, Part, Size, State};
use std::{borrow::Cow, cell::{OnceCell, RefCell}};

const TILE: i32 = 56;
/// Of the style sheet
const PAD: i32 = 20;
const SPACE: i32 = 16;
/// Two lines, on the smallest monitor
const LEAST: i32 = 48;
/// Lines and characters that are drawn. All of them are laid out at once, which holds up the whole shell
const MOST: (usize, usize) = (1000, 20_000);
/// Between two texts to compare
const APART: i32 = 32;

mod imp {
    use super::*;
    /// The labels of the texts, and what is behind the words that are marked
    pub struct Page { pub marks: RefCell<Vec<(usize, usize)>>, pub label: RefCell<Option<gtk4::Label>>, /** Its color is that of a mark */ pub ink: gtk4::Box }
    impl Default for Page { fn default() -> Self { Self { marks: RefCell::default(), label: RefCell::default(), ink: gtk4::Box::builder().css_classes(["mark-ink"]).visible(false).build() } } }
    #[glib::object_subclass]
    impl ObjectSubclass for Page {
        const NAME: &'static str = "ShellPage";
        type Type = super::Page;
        type ParentType = gtk4::Box;
    }
    impl ObjectImpl for Page {}
    impl BoxImpl for Page {}
    impl WidgetImpl for Page {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let marks = self.marks.borrow();
            if let (Some(label), false) = (&*self.label.borrow(), marks.is_empty()) {
                let layout = label.layout();
                let origin = label.compute_point(&*self.obj(), &graphene::Point::new(0.0, 0.0)).unwrap_or_default();
                let (dx, dy) = label.layout_offsets();
                let (dx, dy) = (origin.x() + dx as f32, origin.y() + dy as f32);
                let unit = pango::SCALE as f32;
                let size = label.pango_context().font_description().map_or(18.0, |f| f.size() as f32 / unit);
                let mut line = layout.iter();
                loop {
                    let base = line.baseline() as f32 / unit;
                    if let Some(l) = line.line_readonly() {
                        for &(from, to) in marks.iter() {
                            let (start, end) = (l.start_index() as usize, (l.start_index() + l.length()) as usize);
                            if to <= start || from >= end { continue }
                            for x in l.x_ranges(from.max(start) as i32, to.min(end) as i32).as_chunks::<2>().0 {
                                // Those of the line are from the left edge of the layout
                                let (a, b) = (x[0] as f32 / unit, x[1] as f32 / unit);
                                let rect = graphene::Rect::new(dx + a - 3.0, dy + base - size, b - a + 6.0, size * 1.32);
                                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, 6.0));
                                snapshot.append_color(&self.ink.color(), &rect);
                                snapshot.pop();
                            }
                        }
                    }
                    if !line.next_line() { break }
                }
            }
            self.parent_snapshot(snapshot);
        }
    }
}
glib::wrapper! {
    pub struct Page(ObjectSubclass<imp::Page>)
        @extends gtk4::Box, gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

pub struct Body {
    pub root: gtk4::Box,
    tile: gtk4::Overlay,
    cookie: Blob,
    sign: gtk4::Label,
    image: gtk4::Image,
    caption: gtk4::Label,
    /// One for each size. GTK only reads the style of a changed class in the next frame, and the height is needed now
    texts: [gtk4::Label; 4],
    /// Rendered Markdown when `body.markdown` is true
    md: gtk4::Box,
    images: Images,
    page: Page,
    /// The text to compare with and its caption
    before: gtk4::Label,
    was: gtk4::Label,
    captions: gtk4::Box,
    detail: gtk4::Label,
    scroll: gtk4::ScrolledWindow,
    /// What is next to each other, below or instead of the text
    parts: gtk4::Box,
    things: RefCell<Vec<Thing>>,
    /// How far a transfer or action is
    progress: OnceCell<Meter>,
    chart: Chart,
    texts_box: gtk4::Box,
    shown: RefCell<(u64, Option<protocol::Body>)>,
}

/// The widgets of a part, with the line that leads to it
struct Thing { line: Option<Line>, root: gtk4::Box, mark: gtk4::Overlay, blob: Blob, sign: gtk4::Label, ring: Ring, signal: Signal, title: gtk4::Label, text: gtk4::Label }

/// Of the icon of a part, with room for a ring
const THING: i32 = 72;
const THING_WIDTH: i32 = 200;

impl Thing {
    fn new(parent: &gtk4::Box, first: bool) -> Self {
        let line = (!first).then(|| {
            let line = Line::new(glyph("cancel"));
            line.root.set_size_request(-1, THING);
            line.root.set_valign(gtk4::Align::Start);
            parent.append(&line.root);
            line
        });
        let blob = Blob::new(Shape { lobes: 7, size: 56.0, depth: 0.0, turn: 0.0 });
        blob.set_size_request(THING, THING);
        let sign = gtk4::Label::builder().css_classes(["sign"]).build();
        let mark = gtk4::Overlay::builder().child(&blob).css_classes(["mark"]).halign(gtk4::Align::Center).build();
        mark.add_overlay(&sign);
        let (ring, signal) = (Ring::new(&mark), Signal::new(34));
        mark.add_overlay(&signal.root);
        let label = |class: &str| gtk4::Label::builder().css_classes([class]).max_width_chars(1).ellipsize(EllipsizeMode::End).build();
        let (title, text) = (label("title"), label("hint"));
        let root = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["thing"]).width_request(THING_WIDTH).build();
        for w in [mark.upcast_ref::<gtk4::Widget>(), title.upcast_ref(), text.upcast_ref()] { root.append(w) }
        parent.append(&root);
        Self { line, root, mark, blob, sign, ring, signal, title, text }
    }

    fn show(&self, part: &Part, linked: bool, before: Option<&Part>) {
        let animate = before.is_some();
        self.root.set_hexpand(!linked);
        self.root.set_visible(true);
        if let Some(line) = &self.line { line.root.set_visible(linked); line.show(part.link, animate) }
        let icon = part.icon.clone().unwrap_or_default();
        let level = icon.level.as_ref();
        self.sign.set_text(icon.name.as_deref().map(glyph).or(icon.text.as_deref()).filter(|_| level.is_none_or(|l| l.form == Form::Ring)).unwrap_or_default());
        if icon.name.is_some() { self.sign.remove_css_class("letter") } else { self.sign.add_css_class("letter") }
        let same = before.and_then(|old| old.icon.as_ref()).is_some_and(|old| (&old.name, &old.text) == (&icon.name, &icon.text));
        if animate && !same { self.ring.show(level.map(|level| Level { value: 0.0, ..level.clone() }).as_ref(), false) }
        self.ring.show(level, animate);
        self.signal.show(level, animate && same);
        let state = match part.state { State::Active => "active", State::Urgent => "urgent", State::Quiet => "quiet", State::Disabled => "off", _ => "plain" };
        self.root.set_css_classes(&["thing", state]);
        self.blob.set_shape(Shape { lobes: 7, size: 56.0, depth: if part.state == State::Active { 0.06 } else { 0.0 }, turn: if part.state == State::Active { 0.0 } else { -0.2 } }, animate);
        self.mark.set_visible(part.icon.is_some());
        self.title.set_text(part.title.as_deref().unwrap_or_default());
        self.text.set_text(part.text.as_deref().unwrap_or_default());
    }
}

const CLASSES: [&[&str]; 4] = [&["text"], &["text", "middle"], &["text", "large"], &["text", "mono"]];

/// How large a text is depends on how much there is to read
fn size(body: &protocol::Body) -> Size {
    let text = body.text.as_deref().unwrap_or_default();
    match (body.size, text.chars().count(), text.trim_end().lines().count()) {
        (Size::Auto, 0..=24, 0..=1) => Size::Large,
        (Size::Auto, 0..=120, 0..=3) => Size::Auto,
        (Size::Auto, ..) => Size::Small,
        (size, ..) => size,
    }
}

/// No more than these lines and characters, with a sign that there is more
pub fn cut(text: &str, (lines, letters): (usize, usize)) -> Cow<'_, str> {
    let line = text.match_indices('\n').nth(lines - 1).map(|(at, _)| at).filter(|at| !text[*at..].trim().is_empty());
    let letter = text.char_indices().nth(letters).map(|(at, _)| at);
    match line.into_iter().chain(letter).min() { Some(at) => format!("{}…", text[..at].trim_end()).into(), None => text.into() }
}

impl Body {
    pub fn new(images: Images) -> Self {
        let cookie = Blob::new(Shape { lobes: 9, size: TILE as f64, depth: 0.06, turn: 0.0 });
        cookie.set_size_request(TILE, TILE);
        let tile = gtk4::Overlay::builder().css_classes(["about"]).child(&cookie).valign(gtk4::Align::Start).overflow(gtk4::Overflow::Hidden).build();
        let (sign, image) = (gtk4::Label::builder().css_classes(["sign"]).build(), gtk4::Image::builder().pixel_size(TILE).build());
        tile.add_overlay(&sign);
        tile.add_overlay(&image);
        // They fill the width that there is, and do not ask for more
        let label = |class: &str| gtk4::Label::builder().css_classes([class]).xalign(0.0).max_width_chars(1).build();
        let (caption, detail) = (label("caption"), label("detail"));
        caption.set_ellipsize(EllipsizeMode::End);
        detail.set_wrap(true);
        detail.set_wrap_mode(WrapMode::WordChar);
        detail.set_lines(2);
        detail.set_ellipsize(EllipsizeMode::End);
        let page: Page = glib::Object::builder().property("valign", gtk4::Align::Start).property("spacing", APART).build();
        page.append(&page.imp().ink);
        let before = gtk4::Label::builder().css_classes(["text", "before"]).xalign(0.0).yalign(0.0).hexpand(true).wrap(true).wrap_mode(WrapMode::WordChar).visible(false).build();
        page.append(&before);
        let was = label("caption");
        was.set_ellipsize(EllipsizeMode::End);
        was.set_visible(false);
        for l in [&was, &caption] { l.set_hexpand(true) }
        let captions = gtk4::Box::builder().spacing(APART).build();
        for l in [&was, &caption] { captions.append(l) }
        let sizes = CLASSES.map(|classes| {
            let wrap = if classes.contains(&"mono") { WrapMode::Word } else { WrapMode::WordChar };
            let text = gtk4::Label::builder().xalign(0.0).yalign(0.0).hexpand(true).wrap(true).wrap_mode(wrap).visible(false).build();
            text.set_css_classes(classes);
            page.append(&text);
            text
        });
        let md = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["md", "md-wide"]).hexpand(true).visible(false).build();
        page.append(&md);
        let scroll = gtk4::ScrolledWindow::builder().child(&page).vscrollbar_policy(gtk4::PolicyType::External).hscrollbar_policy(gtk4::PolicyType::External).focusable(false).build();
        let texts = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(4).hexpand(true).valign(gtk4::Align::Center).build();
        let parts = gtk4::Box::builder().css_classes(["parts"]).visible(false).build();
        for w in [captions.upcast_ref::<gtk4::Widget>(), scroll.upcast_ref(), parts.upcast_ref(), detail.upcast_ref()] { texts.append(w) }
        let top = gtk4::Box::builder().spacing(SPACE).build();
        top.append(&tile);
        top.append(&texts);
        let chart = Chart::new();
        chart.set_visible(false);
        let root = gtk4::Box::builder().css_classes(["body"]).orientation(gtk4::Orientation::Vertical).spacing(SPACE).visible(false).build();
        root.append(&top);
        root.append(&chart);
        Self { root, tile, cookie, sign, image, caption, texts: sizes, md, images, page, before, was, captions, detail, scroll, parts, things: RefCell::default(), progress: OnceCell::new(), chart, texts_box: texts, shown: RefCell::default() }
    }

    pub fn show(&self, body: Option<&protocol::Body>) {
        let version = theme_version();
        {
            let cur = self.shown.borrow();
            if cur.0 == version && cur.1.as_ref() == body { return }
        }
        let before = self.shown.replace((version, body.cloned())).1.map(|old| old.parts).unwrap_or_default();
        let new = body.map_or(&[][..], |body| &body.parts);
        self.parts.set_visible(!new.is_empty());
        let mut things = self.things.borrow_mut();
        while things.len() < new.len() { let first = things.is_empty(); things.push(Thing::new(&self.parts, first)) }
        let linked = new.iter().any(|part| part.link != Link::None);
        for (n, thing) in things.iter().enumerate() {
            match new.get(n) {
                Some(part) => thing.show(part, linked, before.get(n)),
                None => { thing.root.set_visible(false); if let Some(line) = &thing.line { line.root.set_visible(false) } }
            }
        }
        drop(things);
        self.root.set_visible(body.is_some());
        let none = protocol::Body::default();
        let body = body.unwrap_or(&none);
        if let Some(part) = body.progress {
            let fresh = self.progress.get().is_none_or(|line| !line.get_visible());
            let line = self.progress.get_or_init(|| {
                let line = Meter::new(MeterKind::Line);
                self.texts_box.insert_child_after(&line, Some(&self.parts));
                line
            });
            line.set_visible(true);
            line.set(part, !fresh);
        } else if let Some(line) = self.progress.get() { line.set_visible(false) }
        let set = |label: &gtk4::Label, text: Option<&String>| {
            label.set_visible(text.is_some_and(|t| !t.is_empty()));
            label.set_text(text.map_or("", String::as_str));
        };
        set(&self.caption, body.caption.as_ref());
        set(&self.detail, body.detail.as_ref());
        let before = body.before.as_deref().filter(|b| b.text.is_some());
        set(&self.was, before.and_then(|b| b.caption.as_ref()));
        let before_text = before.and_then(|b| b.text.as_deref()).map(|t| cut(t, MOST).into_owned());
        set(&self.before, before_text.as_ref());
        // Two columns only if there are two, as a box asks for the height of a text at another width otherwise
        for both in [self.page.upcast_ref::<gtk4::Box>(), &self.captions] { both.set_homogeneous(before.is_some()) }
        self.captions.set_visible(self.was.get_visible() || self.caption.get_visible());
        let here = match size(body) { _ if before.is_some() && !body.mono => 0, _ if body.mono => 3, Size::Large => 2, Size::Auto => 1, Size::Small => 0 };
        let use_md = body.markdown && before.is_none() && body.text.as_deref().is_some_and(|t| !t.trim().is_empty());
        while let Some(child) = self.md.first_child() { self.md.remove(&child) }
        self.md.set_visible(use_md);
        if use_md {
            for label in &self.texts { label.set_visible(false) }
            *self.page.imp().marks.borrow_mut() = vec![];
            *self.page.imp().label.borrow_mut() = None;
            let opts = markdown::Options { width: 720, wide: true, find: body.find.clone(), images: body.images.clone() };
            markdown::render_sync(&self.md, body.text.as_deref().unwrap_or_default(), &opts, &self.images);
            self.scroll.set_visible(true);
        } else {
            let text = body.text.as_deref().map(|text| cut(text, MOST).into_owned());
            let limit = text.as_deref().map_or(0, str::len);
            for (n, label) in self.texts.iter().enumerate() { set(label, text.as_ref().filter(|_| n == here)) }
            let marks = |mark: Mark| body.marks.iter().filter(move |m| m.mark == mark && m.from < m.to && m.from < limit).map(move |m| (m.from, m.to.min(limit)));
            *self.page.imp().marks.borrow_mut() = marks(Mark::Added).collect();
            *self.page.imp().label.borrow_mut() = Some(self.texts[here].clone());
            let struck = pango::AttrList::new();
            for (from, to) in marks(Mark::Removed) {
                let on = |mut a: pango::Attribute| { a.set_start_index(from as u32); a.set_end_index(to as u32); struck.insert(a) };
                on(pango::AttrInt::new_strikethrough(true).into());
                on(pango::AttrInt::new_foreground_alpha(0x7fff).into());
            }
            self.texts[here].set_attributes(Some(&struck));
            self.scroll.set_visible(self.texts[here].get_visible());
        }
        self.page.queue_draw();
        self.scroll.vadjustment().set_value(0.0);
        self.tile.set_visible(body.icon.is_some());
        let icon = body.icon.clone().unwrap_or_default();
        self.sign.set_text(icon.name.as_deref().map(glyph).or(icon.text.as_deref()).unwrap_or_default());
        self.image.set_visible(icon.path.is_some() || icon.app.is_some());
        if let Some(path) = &icon.path { self.image.set_from_file(Some(path)) }
        if let Some(app) = &icon.app { self.image.set_icon_name(Some(app)) }
        let state = if self.image.get_visible() { "image" } else { match body.state { State::Active => "active", State::Urgent => "urgent", _ => "plain" } };
        self.tile.set_css_classes(&["about", state]);
        self.cookie.set_opacity(if state == "active" { 1.0 } else { 0.0 });
        // Only from one line to the next, and not when a page begins
        let had = self.chart.get_visible() && self.root.is_mapped();
        self.chart.set_visible(body.chart.is_some());
        if let Some(chart) = &body.chart { self.chart.show(chart, had) }
    }

    /// Of the block with this width, whose text scrolls if it were higher than `most`
    pub fn height(&self, width: i32, most: i32) -> i32 {
        if !self.root.get_visible() { return 0 }
        let vertical = gtk4::Orientation::Vertical;
        self.root.set_height_request(-1);
        if self.scroll.get_visible() {
            // A scrolled window does not know how high its text is with this width
            let inside = width - 2 * PAD - if self.tile.get_visible() { TILE + SPACE } else { 0 };
            let inside = if self.before.get_visible() { (inside - APART) / 2 } else { inside };
            let text = if self.md.get_visible() {
                self.md.measure(vertical, inside.max(1)).1
            } else {
                self.texts.iter().chain([&self.before]).filter(|t| t.get_visible()).map(|t| t.measure(vertical, inside.max(t.measure(gtk4::Orientation::Horizontal, -1).0)).1).max().unwrap_or(0)
            };
            self.scroll.set_height_request(0);
            let rest = self.root.measure(vertical, width).1;
            self.scroll.set_height_request(text.min((most - rest).max(LEAST)));
        }
        // With an odd height and a scale of 1.5 the panel ends within a pixel, and GTK draws a bright line there
        let height = self.root.measure(vertical, width).1;
        self.root.set_height_request(height + height % 2);
        height + height % 2
    }

    /// Whether there was something to scroll
    pub fn leaf(&self, down: bool) -> bool {
        let at = self.scroll.vadjustment();
        if !self.root.get_visible() || at.upper() <= at.page_size() + 1.0 { return false }
        let step = (at.page_size() - 24.0).max(24.0);
        at.set_value(at.value() + if down { step } else { -step });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_are_cut() {
        for whole in ["", "a", "a\nb", "a\nb\n", "äöüß"] { assert_eq!(cut(whole, (2, 4)), whole) }
        assert_eq!(cut("a\nb\nc", (2, 9)), "a\nb…");
        assert_eq!(cut("äöüßa", (2, 4)), "äöüß…");
        assert_eq!(cut("ab \ncd\ne", (2, 3)), "ab…");
    }

    #[test]
    fn sizes() {
        let of = |text: &str| size(&protocol::Body { text: Some(text.into()), ..Default::default() });
        assert_eq!(of("384 400 km"), Size::Large);
        assert_eq!(of("one\ntwo"), Size::Auto);
        assert_eq!(of("a sentence with a few more words than that"), Size::Auto);
        assert_eq!(of("1\n2\n3\n4"), Size::Small);
        assert_eq!(of(&"word ".repeat(40)), Size::Small);
        assert_eq!(size(&protocol::Body { text: Some("1\n2\n3\n4".into()), size: Size::Large, ..Default::default() }), Size::Large);
    }
}
