//! What is beside the list: a preview of the selected row. It keeps what it shows until there is something for the next
//! row, so it never is empty in between, and only what one can see is made at once.
use crate::{cell::{Images, glyph}, markdown, spring::*, steps::Steps};
use gtk4::{gdk_pixbuf, glib, graphene, pango::{EllipsizeMode, WrapMode}, prelude::*};
use protocol::{Entry, Preview, Step};
use std::{cell::{Cell, RefCell}, collections::HashMap, path::Path, rc::Rc, time::{Duration, SystemTime}};

/// Between the edge of the pane and what is in it
pub const PAD: i32 = 28;
/// Characters of a text that are shown
const MOST: usize = 20_000;
/// Previews that follow each other within this many microseconds do not fade in
const CALM: i64 = 260_000;
/// Of a picture
const TALL: f64 = 280.0;

thread_local! {
    /// The colors of the theme by their role, dark mode flag, and generation counter.
    static THEME: RefCell<(bool, u64, HashMap<String, String>)> = RefCell::default();
}

pub fn set_theme(dark: bool, roles: HashMap<String, String>) {
    THEME.with_borrow_mut(|(was_dark, version, colors)| {
        *was_dark = dark;
        *version += 1;
        *colors = roles;
    });
}
pub fn color(role: &str) -> String { THEME.with_borrow(|(_, _, all)| all.get(role).cloned()).unwrap_or_else(|| "#888888".into()) }
pub fn is_dark() -> bool { THEME.with_borrow(|(dark, _, _)| *dark) }
pub fn theme_version() -> u64 { THEME.with_borrow(|(_, version, _)| *version) }

pub struct Pane {
    pub root: gtk4::Overlay,
    scroll: gtk4::ScrolledWindow,
    page: gtk4::Box,
    more: gtk4::Box,
    images: Images,
    shown: RefCell<(u64, Preview)>,
    /// The lines with a state, to change them where they are
    entries: RefCell<Vec<Lines>>,
    /// A newer preview ends what is still to be done for an older one
    turn: Rc<Cell<u64>>,
    /// Active viewport-budgeted Markdown preview stream, if any
    stream: RefCell<Option<markdown::Stream>>,
    fade: Cell<Spring>,
    shown_at: Cell<i64>,
    at: Cell<Spring>,
    last: Cell<i64>,
    ticking: Cell<bool>,
    clock: RefCell<Option<glib::SourceId>>,
    width: Cell<i32>,
}
struct Lines { root: gtk4::Box, steps: Steps, title: gtk4::Label, hint: gtk4::Label }

fn label(class: &str) -> gtk4::Label { gtk4::Label::builder().css_classes(class.split(' ').collect::<Vec<_>>()).xalign(0.0).yalign(0.0).max_width_chars(0).hexpand(true).wrap(true).wrap_mode(WrapMode::WordChar).build() }
fn short(class: &str) -> gtk4::Label { gtk4::Label::builder().css_classes([class]).xalign(0.0).ellipsize(EllipsizeMode::End).build() }

/// `2:07`
fn time(seconds: f64) -> String {
    let all = seconds.max(0.0) as u64;
    if all >= 3600 { format!("{}:{:02}:{:02}", all / 3600, all / 60 % 60, all % 60) } else { format!("{}:{:02}", all / 60, all % 60) }
}
fn now() -> f64 { SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0.0, |t| t.as_secs_f64()) }

/// Pango markup for plain text with the words of `find` marked
pub fn mark_plain(text: &str, find: &[String]) -> String {
    let mut out = String::new();
    let mut rest = text;
    let fg = color("on-tertiary-container");
    let bg = color("tertiary-container");
    while let Some((at, end)) = place(rest, find) {
        out += &glib::markup_escape_text(&rest[..at]);
        out += &format!("<span color='{fg}' bgcolor='{bg}' weight='700'>{}</span>", glib::markup_escape_text(&rest[at..end]));
        rest = &rest[end..];
    }
    if !rest.is_empty() { out += &glib::markup_escape_text(rest) }
    out
}

/// The first of the words in a text, whatever its letters are, as long as they have the same length in both cases
pub fn place(text: &str, find: &[String]) -> Option<(usize, usize)> {
    if find.is_empty() { return None }
    let lower: String = text.chars().map(|c| { let mut l = c.to_lowercase(); match (l.next(), l.next()) { (Some(l), None) if l.len_utf8() == c.len_utf8() => l, _ => c } }).collect();
    find.iter().filter(|w| !w.is_empty()).filter_map(|word| lower.find(word.as_str()).map(|at| (at, at + word.len()))).min_by_key(|(at, end)| (*at, usize::MAX - end))
}

impl Pane {
    pub fn new(images: Images) -> Rc<Self> {
        let page = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["page"]).valign(gtk4::Align::Start).build();
        let scroll = gtk4::ScrolledWindow::builder().child(&page).vscrollbar_policy(gtk4::PolicyType::External).hscrollbar_policy(gtk4::PolicyType::Never).focusable(false).hexpand(true).build();
        let more = gtk4::Box::builder().css_classes(["more"]).valign(gtk4::Align::End).height_request(56).can_target(false).build();
        let root = gtk4::Overlay::builder().css_classes(["pane"]).child(&scroll).overflow(gtk4::Overflow::Hidden).visible(false).build();
        root.add_overlay(&more);
        let still = |kind| Cell::new(Spring::new(0.0, kind));
        let this = Rc::new(Self { root, scroll, page, more, images, shown: RefCell::default(), entries: RefCell::default(), turn: Rc::new(Cell::new(0)), stream: RefCell::default(), fade: Cell::new(Spring::new(1.0, EFFECTS)), shown_at: Cell::new(0), at: still(SCROLL), last: Cell::new(0), ticking: Cell::new(false), clock: RefCell::new(None), width: Cell::new(0) });
        // Whether there is more below, and scroll-driven streaming for long Markdown notes
        this.scroll.vadjustment().connect_local("value-changed", false, glib::clone!(#[weak] this, #[upgrade_or] None, move |_| {
            this.on_scroll_changed(true);
            None
        }));
        this.scroll.vadjustment().connect_local("changed", false, glib::clone!(#[weak] this, #[upgrade_or] None, move |_| {
            this.on_scroll_changed(false);
            None
        }));
        this
    }

    fn on_scroll_changed(&self, user_scrolled: bool) {
        let at = self.scroll.vadjustment();
        let has_more = if let Some(stream) = self.stream.borrow().as_ref() {
            stream.on_scroll(&self.scroll, user_scrolled);
            stream.has_more()
        } else {
            false
        };
        let opacity = if has_more { 1.0 } else { ((at.upper() - at.page_size() - at.value()) / 56.0).clamp(0.0, 1.0) };
        self.more.set_opacity(opacity);
    }

    pub fn set_width(&self, width: i32) { if self.width.replace(width) != width { self.root.set_size_request(width, -1) } }

    pub fn clear(self: &Rc<Self>) { if self.shown.borrow().1 != Preview::default() { self.show(Preview::default()) } }

    pub fn show(self: &Rc<Self>, new: Preview) {
        let version = theme_version();
        let (old_version, old) = self.shown.replace((version, new.clone()));
        if old_version == version && old == new { return }
        // The same thing with another state: only its lines change, and the reader stays where they are
        let only = |p: &Preview| Preview { id: String::new(), entries: vec![], ..p.clone() };
        let names = |p: &Preview| p.entries.iter().map(|e| (e.title.clone(), e.section.clone())).collect::<Vec<_>>();
        if old_version == version && only(&old) == only(&new) && names(&old) == names(&new) { return self.states(&new.entries, true) }
        let same = old.title == new.title && old.caption == new.caption;
        self.turn.set(self.turn.get() + 1);
        *self.stream.borrow_mut() = None;
        while let Some(child) = self.page.first_child() { self.page.remove(&child) }
        self.entries.borrow_mut().clear();
        if !same { self.jump(0.0) }
        let text = |class: &str, text: &Option<String>| if let Some(text) = text.as_deref().filter(|t| !t.is_empty()) { let l = label(class); l.set_text(text); self.page.append(&l) };
        text("pane-caption", &new.caption);
        text(if new.markdown { "pane-title md-title" } else { "pane-title" }, &new.title);
        self.facts(&new);
        if let Some(path) = &new.image { self.picture(path) }
        self.lines(&new);
        let plain = new.text.as_deref().unwrap_or_default();
        let plain = plain.char_indices().nth(MOST).map_or(plain, |(at, _)| &plain[..at]);
        let mut mark = None;
        if !plain.trim().is_empty() {
            if new.markdown {
                let width = self.width.get();
                let wide = width >= 650;
                let md = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .css_classes(if wide { ["md", "md-wide"] } else { ["md", "md-narrow"] })
                    .build();
                self.page.append(&md);
                let opts = markdown::Options { width, wide, find: new.find.clone(), images: new.images.clone() };
                let this = Rc::downgrade(self);
                let (matched, stream) = markdown::render_incremental(
                    &md,
                    &self.scroll,
                    plain,
                    opts,
                    &self.images,
                    self.turn.clone(),
                    self.turn.get(),
                    move |widget| {
                        if let Some(pane) = this.upgrade() {
                            pane.go_to(widget);
                        }
                    },
                );
                mark = matched;
                *self.stream.borrow_mut() = stream;
            } else if new.mono {
                let l = label("code");
                l.set_wrap_mode(WrapMode::Char);
                let trimmed = plain.trim_end();
                l.set_markup(&mark_plain(trimmed, &new.find));
                if place(trimmed, &new.find).is_some() { mark = Some(l.clone().upcast()) }
                self.page.append(&l);
            } else {
                for para in plain.split("\n\n").filter(|p| !p.trim().is_empty()) {
                    let l = label("prose");
                    l.set_markup(&mark_plain(para.trim(), &new.find));
                    if mark.is_none() && place(para, &new.find).is_some() { mark = Some(l.clone().upcast()) }
                    self.page.append(&l);
                }
            }
        }
        if let Some(mark) = mark { self.go_to(mark) }
        // One after the other while a key is held would only flicker
        let now = glib::monotonic_time();
        let soon = now - self.shown_at.replace(now) < CALM;
        let mut fade = self.fade.get();
        if same || soon || !animated() || new == Preview::default() { if !same { fade.jump(1.0) } } else { fade.jump(0.4); fade.target = 1.0 }
        self.fade.set(fade);
        self.moving();
    }

    fn picture(&self, path: &Path) {
        let Some((_, w, h)) = gdk_pixbuf::Pixbuf::file_info(path) else { return };
        let room = f64::from((self.width.get() - 2 * PAD).max(64));
        let scale = (room / w as f64).min(TALL / h as f64).min(1.0);
        let size = (((w as f64 * scale) as i32).max(1), ((h as f64 * scale) as i32).max(1));
        // The frame has the size, or the picture would ask for as much height as it likes
        let frame = gtk4::Overlay::builder().css_classes(["photo"]).child(&gtk4::Box::default()).overflow(gtk4::Overflow::Hidden).halign(gtk4::Align::Start).width_request(size.0).height_request(size.1).build();
        let picture = gtk4::Picture::builder().content_fit(gtk4::ContentFit::Cover).build();
        frame.add_overlay(&picture);
        let holder = gtk4::Box::builder().css_classes(["pane-photo"]).build();
        holder.append(&frame);
        self.page.append(&holder);
        self.images.show(path, &picture, Some(size));
    }

    fn facts(&self, new: &Preview) {
        if new.facts.is_empty() { return }
        let all = gtk4::FlowBox::builder().css_classes(["facts"]).selection_mode(gtk4::SelectionMode::None).column_spacing(6).row_spacing(6).max_children_per_line(12).can_target(false).halign(gtk4::Align::Start).build();
        for fact in &new.facts {
            let chip = gtk4::Box::builder().css_classes(["fact"]).spacing(6).build();
            if let Some(sign) = fact.icon.as_ref().and_then(|i| i.name.as_deref().map(glyph).or(i.text.as_deref())) { chip.append(&gtk4::Label::builder().label(sign).css_classes(["sign-of"]).build()) }
            if let Some(name) = &fact.label { chip.append(&gtk4::Label::builder().label(name).css_classes(["name"]).build()) }
            chip.append(&gtk4::Label::builder().label(&fact.value).ellipsize(EllipsizeMode::End).max_width_chars(32).build());
            all.insert(&chip, -1);
        }
        self.page.append(&all);
    }

    fn lines(self: &Rc<Self>, new: &Preview) {
        if new.entries.is_empty() { return self.states(&[], false) }
        let all = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["entries"]).spacing(2).build();
        let mut section = &None;
        for entry in &new.entries {
            if entry.section != *section && let Some(name) = &entry.section { let l = short("entries-head"); l.set_text(name); all.append(&l) }
            section = &entry.section;
            let one = Lines { root: gtk4::Box::builder().css_classes(["entry"]).spacing(12).build(), steps: Steps::new(), title: short("entry-title"), hint: short("entry-hint") };
            one.title.set_hexpand(true);
            one.steps.root.set_size_request(24, -1);
            for w in [one.steps.root.upcast_ref::<gtk4::Widget>(), one.title.upcast_ref(), one.hint.upcast_ref()] { one.root.append(w) }
            all.append(&one.root);
            self.entries.borrow_mut().push(one);
        }
        self.page.append(&all);
        self.states(&new.entries, false);
    }

    /// `animate`: they are those that are there already
    fn states(self: &Rc<Self>, entries: &[Entry], animate: bool) {
        for (one, entry) in self.entries.borrow().iter().zip(entries) {
            one.title.set_text(&entry.title);
            one.steps.set(&[Step { state: entry.state, label: None }], animate);
            for (class, on) in [("running", entry.state == protocol::Progress::Running), ("failed", entry.state == protocol::Progress::Failed), ("later", matches!(entry.state, protocol::Progress::Waiting | protocol::Progress::Skipped))] { if on { one.root.add_css_class(class) } else { one.root.remove_css_class(class) } }
        }
        self.tell_time();
        let counts = entries.iter().any(|e| e.since.is_some());
        let mut clock = self.clock.borrow_mut();
        if !counts { if let Some(clock) = clock.take() { clock.remove() } }
        else if clock.is_none() {
            *clock = Some(glib::timeout_add_local(Duration::from_millis(500), glib::clone!(#[weak(rename_to = this)] self, #[upgrade_or] glib::ControlFlow::Break, move || { this.tell_time(); glib::ControlFlow::Continue })));
        }
    }
    fn tell_time(&self) {
        for (one, entry) in self.entries.borrow().iter().zip(&self.shown.borrow().1.entries) { one.hint.set_text(&entry.since.map(|since| time(now() - since)).or(entry.hint.clone()).unwrap_or_default()) }
    }
    pub fn running(&self) -> bool { self.root.get_visible() && self.entries.borrow().iter().any(|one| one.steps.running()) }
    pub fn turn(&self, turn: f64) { for one in self.entries.borrow().iter() { one.steps.turn(turn) } }

    /// Half of what one can see. Returns whether there is something to move
    pub fn leaf(self: &Rc<Self>, down: bool) -> bool {
        let at = self.scroll.vadjustment();
        let has_more = self.stream.borrow().as_ref().is_some_and(markdown::Stream::has_more);
        if !self.root.get_visible() || (at.upper() <= at.page_size() + 1.0 && !(down && has_more)) { return false }
        if down && has_more && let Some(stream) = self.stream.borrow().as_ref() {
            stream.on_scroll(&self.scroll, true);
        }
        let mut spring = self.at.get();
        if !self.ticking.get() { spring.jump(at.value()) }
        spring.target = (spring.target + at.page_size() / 2.0 * if down { 1.0 } else { -1.0 }).clamp(0.0, (at.upper() - at.page_size()).max(0.0));
        if !animated() { spring.jump(spring.target); at.set_value(spring.target) }
        self.at.set(spring);
        self.moving();
        true
    }
    fn jump(&self, to: f64) { let mut at = self.at.get(); at.jump(to); self.at.set(at); self.scroll.vadjustment().set_value(to) }

    /// Shows this one near the top, as soon as it has a place
    fn go_to(self: &Rc<Self>, what: gtk4::Widget) {
        let (this, turn, tries) = (self, self.turn.get(), Cell::new(0));
        let place = glib::clone!(#[weak] this, #[upgrade_or] glib::ControlFlow::Break, move || {
            if this.turn.get() != turn || tries.replace(tries.get() + 1) > 5 { return glib::ControlFlow::Break }
            let at = this.scroll.vadjustment();
            let Some(p) = what.compute_point(&this.page, &graphene::Point::zero()).filter(|_| what.height() > 0) else { return glib::ControlFlow::Continue };
            // With what is above it, such as its heading
            this.jump((p.y() as f64 - at.page_size() / 3.0).clamp(0.0, (at.upper() - at.page_size()).max(0.0)));
            glib::ControlFlow::Break
        });
        self.scroll.add_tick_callback(move |_, _| place());
    }

    fn moving(self: &Rc<Self>) {
        self.page.set_opacity(self.fade.get().value);
        if self.ticking.replace(true) { return }
        self.last.set(0);
        let this = self;
        self.root.add_tick_callback(glib::clone!(#[weak] this, #[upgrade_or] glib::ControlFlow::Break, move |_, clock| {
            let now = clock.frame_time();
            let last = this.last.replace(now);
            let dt = if last == 0 { 0.0 } else { ((now - last) as f64 / 1e6).min(0.05) };
            let (mut fade, mut at) = (this.fade.get(), this.at.get());
            let going = (at.value != at.target && at.step(dt), fade.step(dt));
            if at.value != this.at.get().value || going.0 { this.scroll.vadjustment().set_value(at.value) }
            this.fade.set(fade);
            this.at.set(at);
            this.page.set_opacity(fade.value);
            this.ticking.set(going.0 || going.1);
            if going.0 || going.1 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        }));
    }
}

impl Drop for Pane {
    fn drop(&mut self) { if let Some(clock) = self.clock.borrow_mut().take() { clock.remove() } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() { assert_eq!((time(-3.0), time(7.9), time(127.0), time(3725.0)), ("0:00".into(), "0:07".into(), "2:07".into(), "1:02:05".into())) }

    #[test]
    fn words_in_a_text() {
        let find = ["ab".to_string(), "abc".into(), "über".into()];
        assert_eq!(place("x ABCd", &find), Some((2, 5)));
        assert_eq!(place("Über", &find), Some((0, 5)));
        // `İ` is longer in lower case, which would move all that is after it
        assert_eq!(place("İab", &find), Some((2, 4)));
        assert_eq!(place("x", &[]), None);
    }
}
