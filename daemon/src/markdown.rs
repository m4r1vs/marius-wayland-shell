//! Shared editorial Markdown renderer for GTK4/Pango/GSK, backed by `markdown-reformed`.
//!
//! Matches the typography, spacing, code palette, and math rendering of Hey Computer's
//! editorial stylesheet (`viewer.css`, `code.json`, `Euler-Math.otf`) directly on the
//! launcher's Material 3 surface with zero WebKit overhead.
use crate::{cell::Images, pane::{color, is_dark, place}};
use gtk4::{gdk, gdk_pixbuf, gio, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};
use hypher::{Lang, hyphenate};
use markdown_reformed::{
    Alignment, Block, CalloutKind, Inline, ListItem, MathItem, MathLayout, ParseOptions,
    PathOp, colors as code_colors, glyph_outline, highlight::TokenRun, highlight_lines_cached,
    layout_math, parse_with, try_cached_lines,
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Maximum characters rendered in a single view
const MOST: usize = 20_000;
/// Maximum height of an embedded local image
const MAX_IMAGE_HEIGHT: f64 = 280.0;
/// Maximum top-level list items rendered in one streaming chunk
const LIST_CHUNK_ITEMS: usize = 6;
/// Maximum table body rows rendered in one streaming chunk (further scaled by column count)
const TABLE_CHUNK_MAX_ROWS: usize = 10;
/// Target cell count per table streaming chunk
const TABLE_CHUNK_TARGET_CELLS: usize = 35;
/// Initial Frame #1 target height relative to viewport height (leaves room for pane header/padding)
const FIRST_VIEWPORTS: f64 = 1.15;
/// Post-Frame-#1 top-up height relative to viewport height (stops after this until the user scrolls)
const TOPUP_VIEWPORTS: f64 = 1.8;
/// Scroll-ahead buffer below the visible viewport bottom once scrolling begins
const SCROLL_AHEAD_VIEWPORTS: f64 = 1.5;
/// Maximum widget-cost budget for synchronous Frame #1
const FIRST_MAX_COST: usize = 20;
/// Maximum chunk index for a `find` match to be included synchronously in Frame #1
const SYNC_FIND_MAX_CHUNKS: usize = 12;
/// Maximum widget-cost budget when stretching Frame #1 to include a near-top `find` match
const SYNC_FIND_MAX_COST: usize = 28;
/// Per-frame time budget for incremental streaming / deep-`find` seek ticks
const FRAME_TICK_BUDGET_MS: u64 = 5;
/// Height budget per incremental streaming batch (px)
const STEP_TARGET_HEIGHT: f64 = 480.0;
/// Widget-cost budget per incremental streaming batch
const STEP_MAX_COST: usize = 8;
/// Maximum chunks appended in a single frame tick when seeking a deep `find` match
const SEEK_MAX_CHUNKS_PER_FRAME: usize = 3;
/// Fallback viewport height before `ScrolledWindow` has its first allocation
const DEFAULT_VIEWPORT_H: f64 = 750.0;
/// Maximum cached image dimension entries in memory
const MAX_IMAGE_DIMS_CACHE: usize = 256;

/// Sizing derived from one base `rem` unit (`13.6px` in narrow split panes, `16.0px` in wide text views)
#[derive(Clone, Copy)]
struct Metrics {
    rem: f32,
}

impl Metrics {
    fn for_width(wide: bool) -> Self {
        Self { rem: if wide { 16.0 } else { 13.6 } }
    }
    fn prose(&self) -> f32 { self.rem * 1.25 }
    fn code(&self) -> f32 { self.rem }
    fn heading(&self, level: u8) -> f32 {
        self.rem * match level { 1 => 2.0, 2 => 1.56, 3 => 1.3, 4 => 1.15, _ => 1.05 }
    }
    fn callout_body(&self) -> f32 { self.rem * 1.12 }
    fn table_cell(&self) -> f32 { self.rem * 1.05 }
    fn display_math(&self) -> f32 { self.rem * 1.26 }
}

/// Options controlling a Markdown render pass
#[derive(Clone)]
pub struct Options {
    pub width: i32,
    pub wide: bool,
    pub find: Vec<String>,
    /// Explicit local image allowlist; unlisted paths and network URLs are never loaded
    pub images: BTreeMap<String, PathBuf>,
}

/// Pre-rendered GPU vector geometry for a single math expression at a concrete pixel size
#[derive(Clone)]
struct BuiltMath {
    path: gsk::Path,
    rules: Vec<graphene::Rect>,
    width: f32,
    ascent: f32,
    descent: f32,
}

impl BuiltMath {
    /// Coordinates relative to `(0, 0)` on the baseline (y downwards)
    fn build(layout: &MathLayout, px: f32) -> Self {
        let builder = gsk::PathBuilder::new();
        let mut rules = Vec::new();
        for item in &layout.items {
            match *item {
                MathItem::Glyph { id, x, y, size } => {
                    if let Some(ops) = glyph_outline(id, size * px) {
                        let (ox, oy) = (x * px, y * px);
                        for op in ops {
                            match op {
                                PathOp::MoveTo(px0, py0) => builder.move_to(ox + px0, oy + py0),
                                PathOp::LineTo(px0, py0) => builder.line_to(ox + px0, oy + py0),
                                PathOp::QuadTo(cx, cy, px0, py0) => {
                                    builder.quad_to(ox + cx, oy + cy, ox + px0, oy + py0)
                                }
                                PathOp::CurveTo(cx0, cy0, cx1, cy1, px0, py0) => builder.cubic_to(
                                    ox + cx0, oy + cy0, ox + cx1, oy + cy1, ox + px0, oy + py0,
                                ),
                                PathOp::Close => builder.close(),
                            }
                        }
                    }
                }
                MathItem::Rule { x, y, width, height } => {
                    rules.push(graphene::Rect::new(
                        x * px,
                        y * px,
                        (width * px).max(0.75),
                        (height * px).max(0.75),
                    ));
                }
            }
        }
        Self {
            path: builder.to_path(),
            rules,
            width: layout.width * px,
            ascent: layout.ascent * px,
            descent: layout.descent * px,
        }
    }

    fn draw(&self, snapshot: &gtk4::Snapshot, fg: &gdk::RGBA) {
        snapshot.append_fill(&self.path, gsk::FillRule::Winding, fg);
        for rule in &self.rules {
            snapshot.append_color(fg, rule);
        }
    }
}

// ---- Display math widget

mod math_imp {
    use super::*;

    #[derive(Default)]
    pub struct MathWidget {
        pub(super) built: RefCell<Option<BuiltMath>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MathWidget {
        const NAME: &'static str = "ShellMathWidget";
        type Type = super::MathWidget;
        type ParentType = gtk4::Widget;
        fn class_init(class: &mut Self::Class) { class.set_css_name("mathview"); }
    }

    impl ObjectImpl for MathWidget {}

    impl WidgetImpl for MathWidget {
        fn measure(&self, orientation: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let Some(built) = self.built.borrow().clone() else { return (0, 0, -1, -1) };
            let (size, baseline) = match orientation {
                gtk4::Orientation::Horizontal => (built.width.ceil() as i32 + 4, -1),
                _ => ((built.ascent + built.descent).ceil() as i32 + 4, built.ascent.ceil() as i32 + 2),
            };
            (size.max(1), size.max(1), baseline, baseline)
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let Some(built) = self.built.borrow().clone() else { return };
            let widget = self.obj();
            let fg = widget.color();
            let x = ((widget.width() as f32 - built.width) / 2.0).max(2.0);
            let y = built.ascent + 2.0;
            snapshot.save();
            snapshot.translate(&graphene::Point::new(x, y));
            built.draw(snapshot, &fg);
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    pub struct MathWidget(ObjectSubclass<math_imp::MathWidget>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl MathWidget {
    fn new(built: BuiltMath) -> Self {
        let w: Self = glib::Object::new();
        *w.imp().built.borrow_mut() = Some(built);
        w.set_halign(gtk4::Align::Center);
        w
    }
}

// ---- Inline rich text with embedded GPU vector math

#[derive(Clone)]
struct InlineMathSlot {
    byte_index: usize,
    built: BuiltMath,
    struck: bool,
    fg: Option<gdk::RGBA>,
}

mod rich_imp {
    use super::*;

    #[derive(Default)]
    pub struct RichLine {
        pub label: RefCell<Option<gtk4::Label>>,
        pub(super) slots: RefCell<Vec<InlineMathSlot>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RichLine {
        const NAME: &'static str = "ShellRichLine";
        type Type = super::RichLine;
        type ParentType = gtk4::Box;
    }

    impl ObjectImpl for RichLine {}
    impl BoxImpl for RichLine {}

    impl WidgetImpl for RichLine {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.parent_snapshot(snapshot);
            let slots = self.slots.borrow();
            if slots.is_empty() { return }
            let Some(label) = self.label.borrow().clone() else { return };
            let layout = label.layout();
            let origin = label.compute_point(&*self.obj(), &graphene::Point::zero()).unwrap_or_default();
            let (ox, oy) = label.layout_offsets();
            let (dx, dy) = (origin.x() + ox as f32, origin.y() + oy as f32);
            let scale = pango::SCALE as f32;
            let default_fg = label.color();

            // Precompute line baselines once for fast lookup
            let mut lines = Vec::new();
            let mut iter = layout.iter();
            loop {
                if let Some(line) = iter.line_readonly() {
                    let start = line.start_index() as usize;
                    let end = start + line.length() as usize;
                    lines.push((start, end, iter.baseline() as f32 / scale));
                }
                if !iter.next_line() { break }
            }

            for slot in slots.iter() {
                let pos = layout.index_to_pos(slot.byte_index as i32);
                let x = pos.x() as f32 / scale + 1.5;
                let baseline = lines
                    .iter()
                    .find(|(s, e, _)| slot.byte_index >= *s && slot.byte_index < *e)
                    .map(|(_, _, b)| *b)
                    .unwrap_or_else(|| pos.y() as f32 / scale + slot.built.ascent);
                let fg = slot.fg.unwrap_or(default_fg);
                snapshot.save();
                snapshot.translate(&graphene::Point::new(dx + x, dy + baseline));
                slot.built.draw(snapshot, &fg);
                if slot.struck {
                    let y = -slot.built.ascent * 0.35;
                    let thick = (slot.built.ascent * 0.09).max(1.0);
                    snapshot.append_color(&fg, &graphene::Rect::new(0.0, y, slot.built.width, thick));
                }
                snapshot.restore();
            }
        }
    }
}

glib::wrapper! {
    pub struct RichLine(ObjectSubclass<rich_imp::RichLine>)
        @extends gtk4::Box, gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

impl RichLine {
    fn new(label: gtk4::Label, slots: Vec<InlineMathSlot>) -> Self {
        let w: Self = glib::Object::builder().property("orientation", gtk4::Orientation::Vertical).build();
        w.append(&label);
        *w.imp().label.borrow_mut() = Some(label);
        *w.imp().slots.borrow_mut() = slots;
        w
    }
}

// ---- Height-for-width table container (prevents GtkScrolledWindow's propagate_natural_height warning & height bloat)

mod table_imp {
    use super::*;

    #[derive(Default)]
    pub struct TableFrame {
        pub(super) scroll: RefCell<Option<gtk4::ScrolledWindow>>,
        pub(super) grid: RefCell<Option<gtk4::Grid>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TableFrame {
        const NAME: &'static str = "ShellTableFrame";
        type Type = super::TableFrame;
        type ParentType = gtk4::Widget;
        fn class_init(class: &mut Self::Class) { class.set_css_name("box"); }
    }

    impl ObjectImpl for TableFrame {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for TableFrame {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(scroll) = self.scroll.borrow().clone() else { return (0, 0, -1, -1) };
            let _ = scroll.measure(orientation, for_size);
            match orientation {
                gtk4::Orientation::Horizontal => (0, 0, -1, -1),
                _ => {
                    if for_size < 0 {
                        return (0, 0, -1, -1);
                    }
                    let Some(grid) = self.grid.borrow().clone() else { return (0, 0, -1, -1) };
                    let (grid_min_w, _, _, _) = grid.measure(gtk4::Orientation::Horizontal, -1);
                    let w = for_size.max(grid_min_w).max(1);
                    let (min_h, nat_h, _, _) = grid.measure(gtk4::Orientation::Vertical, w);
                    (min_h, nat_h, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(scroll) = self.scroll.borrow().as_ref() {
                scroll.allocate(width, height, baseline, None);
            }
        }
    }
}

glib::wrapper! {
    pub struct TableFrame(ObjectSubclass<table_imp::TableFrame>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl TableFrame {
    fn new(grid: &gtk4::Grid) -> Self {
        let scroll = gtk4::ScrolledWindow::builder()
            .child(grid)
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::External)
            .propagate_natural_height(false)
            .kinetic_scrolling(false)
            .focusable(false)
            .build();
        let w: Self = glib::Object::new();
        w.set_css_classes(&["md-table-scroll"]);
        w.set_overflow(gtk4::Overflow::Hidden);
        w.set_hexpand(true);
        scroll.set_parent(&w);
        *w.imp().scroll.borrow_mut() = Some(scroll);
        *w.imp().grid.borrow_mut() = Some(grid.clone());
        w
    }
}

// ---- Color helpers

fn parse_hex(hex: &str) -> (u16, u16, u16) {
    let h = hex.trim().trim_start_matches('#');
    if h.len() >= 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(128);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(128);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(128);
        return (u16::from(r) * 257, u16::from(g) * 257, u16::from(b) * 257);
    }
    (0x8080, 0x8080, 0x8080)
}

fn parse_rgba(hex: &str) -> gdk::RGBA {
    gdk::RGBA::parse(hex).unwrap_or_else(|_| gdk::RGBA::new(0.5, 0.5, 0.5, 1.0))
}

fn role_rgb(role: &str) -> (u16, u16, u16) { parse_hex(&color(role)) }

fn insert_attr(list: &pango::AttrList, mut attr: pango::Attribute, start: usize, end: usize) {
    if start >= end { return }
    attr.set_start_index(start as u32);
    attr.set_end_index(end as u32);
    list.insert(attr);
}

// ---- Language detection and soft-hyphenation (EN + DE)

fn detect_lang(text: &str) -> Lang {
    let (mut de, mut en) = (0i32, 0i32);
    for ch in text.chars() {
        if matches!(ch, 'ä' | 'ö' | 'ü' | 'Ä' | 'Ö' | 'Ü' | 'ß') { de += 2 }
    }
    for word in text.split(|c: char| !c.is_alphabetic()).take(400) {
        match word.to_ascii_lowercase().as_str() {
            "und" | "der" | "die" | "das" | "nicht" | "mit" | "ein" | "eine" | "ist" | "auf" | "auch" | "sich" | "werden" | "oder" => de += 1,
            "the" | "and" | "that" | "with" | "from" | "this" | "have" | "which" | "there" | "their" | "would" | "about" => en += 1,
            _ => {}
        }
    }
    if de > en { Lang::German } else { Lang::English }
}

fn hyphenate_piece(piece: &str, lang: Lang, out: &mut String) {
    let mut start = 0usize;
    let mut in_word = false;
    for (idx, ch) in piece.char_indices() {
        let alpha = ch.is_alphabetic();
        if alpha && !in_word {
            out.push_str(&piece[start..idx]);
            start = idx;
            in_word = true;
        } else if !alpha && in_word {
            push_hyphenated_word(&piece[start..idx], lang, out);
            start = idx;
            in_word = false;
        }
    }
    if in_word {
        push_hyphenated_word(&piece[start..], lang, out);
    } else {
        out.push_str(&piece[start..]);
    }
}

fn push_hyphenated_word(word: &str, lang: Lang, out: &mut String) {
    if word.chars().count() < 6 {
        out.push_str(word);
        return;
    }
    let mut first = true;
    for syllable in hyphenate(word, lang) {
        if !first { out.push('\u{00AD}') }
        out.push_str(syllable);
        first = false;
    }
}

// ---- Inline attribute builder

#[derive(Clone, Copy, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    link: bool,
    highlight: bool,
}

struct InlineBuilder<'a> {
    text: String,
    attrs: pango::AttrList,
    slots: Vec<InlineMathSlot>,
    find: &'a [String],
    lang: Option<Lang>,
    base_px: f32,
    code_px: f32,
    dark: bool,
}

impl<'a> InlineBuilder<'a> {
    fn new(find: &'a [String], lang: Option<Lang>, base_px: f32, code_px: f32, dark: bool) -> Self {
        Self { text: String::new(), attrs: pango::AttrList::new(), slots: Vec::new(), find, lang, base_px, code_px, dark }
    }

    fn push_inlines(&mut self, inlines: &[Inline], style: InlineStyle) {
        for inline in inlines {
            match inline {
                Inline::Text { text } => self.push_text(text, style, true),
                Inline::SoftBreak => self.text.push(' '),
                Inline::HardBreak => self.text.push('\n'),
                Inline::Strong { content } => self.push_inlines(content, InlineStyle { bold: true, ..style }),
                Inline::Emphasis { content } => self.push_inlines(content, InlineStyle { italic: true, ..style }),
                Inline::Strike { content } => self.push_inlines(content, InlineStyle { strike: true, ..style }),
                Inline::Highlight { content } => self.push_inlines(content, InlineStyle { highlight: true, ..style }),
                Inline::Link { content, .. } => self.push_inlines(content, InlineStyle { link: true, ..style }),
                Inline::Code { text } => self.push_code(text, style),
                Inline::Tag { name } => self.push_tag(name),
                Inline::FootnoteRef { number, .. } => self.push_footnote_ref(*number),
                Inline::Math { tex } | Inline::DisplayMath { tex } => self.push_math(tex, style),
                Inline::Image { alt, .. } => {
                    let label = if alt.trim().is_empty() { "image" } else { alt.trim() };
                    self.push_disarmed_inline(label);
                }
            }
        }
    }

    fn apply_style(&self, start: usize, end: usize, style: InlineStyle) {
        if style.bold { insert_attr(&self.attrs, pango::AttrInt::new_weight(pango::Weight::Bold).into(), start, end) }
        if style.italic { insert_attr(&self.attrs, pango::AttrInt::new_style(pango::Style::Italic).into(), start, end) }
        if style.strike { insert_attr(&self.attrs, pango::AttrInt::new_strikethrough(true).into(), start, end) }
        if style.link {
            let (r, g, b) = role_rgb("primary");
            insert_attr(&self.attrs, pango::AttrColor::new_foreground(r, g, b).into(), start, end);
        }
        if style.highlight {
            // Flexoki warm yellow highlight matching obsidian-hey-computer (`--hc-yellow`)
            let (r, g, b) = if self.dark { (0xd0d0, 0xa2a2, 0x1515) } else { (0xadad, 0x8383, 0x0101) };
            let alpha = if self.dark { 0x4800 } else { 0x3d00 };
            insert_attr(&self.attrs, pango::AttrColor::new_background(r, g, b).into(), start, end);
            insert_attr(&self.attrs, pango::AttrInt::new_background_alpha(alpha).into(), start, end);
        }
    }

    fn apply_find_highlight(&self, start: usize, end: usize) {
        let (fr, fg, fb) = role_rgb("on-tertiary-container");
        let (br, bg, bb) = role_rgb("tertiary-container");
        insert_attr(&self.attrs, pango::AttrColor::new_foreground(fr, fg, fb).into(), start, end);
        insert_attr(&self.attrs, pango::AttrColor::new_background(br, bg, bb).into(), start, end);
        insert_attr(&self.attrs, pango::AttrInt::new_weight(pango::Weight::Bold).into(), start, end);
    }

    fn push_text(&mut self, text: &str, style: InlineStyle, allow_hyphen: bool) {
        let mut rest = text;
        let hyphen_lang = if allow_hyphen && !style.link { self.lang } else { None };
        while let Some((at, end)) = place(rest, self.find) {
            if at > 0 {
                let s = self.text.len();
                if let Some(lang) = hyphen_lang { hyphenate_piece(&rest[..at], lang, &mut self.text) } else { self.text.push_str(&rest[..at]) }
                self.apply_style(s, self.text.len(), style);
            }
            let s = self.text.len();
            self.text.push_str(&rest[at..end]);
            self.apply_style(s, self.text.len(), style);
            self.apply_find_highlight(s, self.text.len());
            rest = &rest[end..];
        }
        if !rest.is_empty() {
            let s = self.text.len();
            if let Some(lang) = hyphen_lang { hyphenate_piece(rest, lang, &mut self.text) } else { self.text.push_str(rest) }
            self.apply_style(s, self.text.len(), style);
        }
    }

    fn push_code(&mut self, code: &str, style: InlineStyle) {
        let start = self.text.len();
        self.text.push('\u{2009}');
        self.push_text(code, InlineStyle { italic: false, ..style }, false);
        self.text.push('\u{2009}');
        let end = self.text.len();
        insert_attr(&self.attrs, pango::AttrString::new_family("JetBrains Mono, JetBrainsMono Nerd Font, monospace").into(), start, end);
        insert_attr(&self.attrs, pango::AttrSize::new_size_absolute((self.code_px * pango::SCALE as f32) as i32).into(), start, end);
        insert_attr(&self.attrs, pango::AttrFontFeatures::new("normal").into(), start, end);
        let (r, g, b) = role_rgb("on-surface-variant");
        insert_attr(&self.attrs, pango::AttrColor::new_background(r, g, b).into(), start, end);
        insert_attr(&self.attrs, pango::AttrInt::new_background_alpha(0x2200).into(), start, end);
    }

    fn push_tag(&mut self, name: &str) {
        let start = self.text.len();
        self.text.push('\u{2009}');
        self.push_text(&format!("#{name}"), InlineStyle::default(), false);
        self.text.push('\u{2009}');
        let end = self.text.len();
        insert_attr(&self.attrs, pango::AttrString::new_family("JetBrains Mono, JetBrainsMono Nerd Font, monospace").into(), start, end);
        insert_attr(&self.attrs, pango::AttrSize::new_size_absolute((self.code_px * 0.92 * pango::SCALE as f32) as i32).into(), start, end);
        insert_attr(&self.attrs, pango::AttrFontFeatures::new("normal").into(), start, end);
        let (fr, fg, fb) = role_rgb("on-surface-variant");
        insert_attr(&self.attrs, pango::AttrColor::new_foreground(fr, fg, fb).into(), start, end);
        insert_attr(&self.attrs, pango::AttrColor::new_background(fr, fg, fb).into(), start, end);
        insert_attr(&self.attrs, pango::AttrInt::new_background_alpha(0x2000).into(), start, end);
    }

    fn push_disarmed_inline(&mut self, alt: &str) {
        let start = self.text.len();
        self.text.push_str(&format!("\u{2009}󰋩 {alt}\u{2009}"));
        let end = self.text.len();
        insert_attr(&self.attrs, pango::AttrString::new_family("JetBrains Mono, JetBrainsMono Nerd Font, Symbols Nerd Font, monospace").into(), start, end);
        insert_attr(&self.attrs, pango::AttrSize::new_size_absolute((self.code_px * 0.88 * pango::SCALE as f32) as i32).into(), start, end);
        let (r, g, b) = role_rgb("primary");
        insert_attr(&self.attrs, pango::AttrColor::new_foreground(r, g, b).into(), start, end);
        insert_attr(&self.attrs, pango::AttrColor::new_background(r, g, b).into(), start, end);
        insert_attr(&self.attrs, pango::AttrInt::new_background_alpha(0x1a00).into(), start, end);
    }

    fn push_footnote_ref(&mut self, number: usize) {
        let start = self.text.len();
        self.text.push_str(&number.to_string());
        let end = self.text.len();
        let (r, g, b) = role_rgb("primary");
        insert_attr(&self.attrs, pango::AttrColor::new_foreground(r, g, b).into(), start, end);
        insert_attr(&self.attrs, pango::AttrSize::new_size_absolute((self.base_px * 0.68 * pango::SCALE as f32) as i32).into(), start, end);
        insert_attr(&self.attrs, pango::AttrInt::new_rise((self.base_px * 0.38 * pango::SCALE as f32) as i32).into(), start, end);
        insert_attr(&self.attrs, pango::AttrInt::new_weight(pango::Weight::Bold).into(), start, end);
    }

    fn push_math(&mut self, tex: &str, style: InlineStyle) {
        let px = self.base_px * 1.06;
        let Some(layout) = layout_math(tex, false) else {
            self.push_code(tex, style);
            return;
        };
        let built = BuiltMath::build(&layout, px);
        let start = self.text.len();
        self.text.push('\u{FFFC}');
        let end = self.text.len();
        let s = pango::SCALE as f32;
        let pad = 3.0;
        let w = ((built.width + pad) * s).ceil() as i32;
        let asc = (built.ascent.max(self.base_px * 0.78) * s).ceil() as i32;
        let desc = (built.descent * s).ceil() as i32;
        let rect = pango::Rectangle::new(0, -asc, w, (asc + desc).max(1));
        insert_attr(&self.attrs, pango::AttrShape::new(&rect, &rect).into(), start, end);
        let fg = if style.link { Some(parse_rgba(&color("primary"))) } else { None };
        self.slots.push(InlineMathSlot { byte_index: start, built, struck: style.strike, fg });
    }

    fn finish_with(self, classes: &[&str], justify: bool, align: gtk4::Justification, xalign: f32, wrap: bool, max_chars: i32) -> gtk4::Widget {
        let label = gtk4::Label::builder()
            .css_classes(classes)
            .xalign(xalign)
            .yalign(0.0)
            .max_width_chars(max_chars)
            .hexpand(true)
            .wrap(wrap)
            .wrap_mode(pango::WrapMode::WordChar)
            .justify(if justify { gtk4::Justification::Fill } else { align })
            .build();
        label.set_text(&self.text);
        // Apply Reforma OpenType features across the whole label; inline code resets to "normal"
        let full = pango::AttrList::new();
        let mut feat: pango::Attribute = pango::AttrFontFeatures::new("\"liga\", \"dlig\", \"salt\", \"ss07\"").into();
        feat.set_start_index(0);
        feat.set_end_index(self.text.len() as u32);
        full.insert(feat);
        full.splice(&self.attrs, 0, 0);
        label.set_attributes(Some(&full));
        if self.slots.is_empty() {
            label.upcast()
        } else {
            RichLine::new(label, self.slots).upcast()
        }
    }

    fn finish(self, classes: &[&str], justify: bool, align: gtk4::Justification, xalign: f32) -> gtk4::Widget {
        self.finish_with(classes, justify, align, xalign, true, 0)
    }
}

// ---- Plain text extraction for `find` matching on blocks

fn inlines_plain(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text { text } | Inline::Code { text } => out.push_str(text),
            Inline::Math { tex } | Inline::DisplayMath { tex } => out.push_str(tex),
            Inline::SoftBreak | Inline::HardBreak => out.push(' '),
            Inline::Strong { content } | Inline::Emphasis { content } | Inline::Strike { content }
            | Inline::Highlight { content } | Inline::Link { content, .. } => inlines_plain(content, out),
            Inline::Tag { name } => { out.push('#'); out.push_str(name) }
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::FootnoteRef { .. } => {}
        }
    }
}

fn block_plain(block: &Block, out: &mut String) {
    match block {
        Block::Heading { content, .. } | Block::Paragraph { content } => inlines_plain(content, out),
        Block::Rule | Block::WidgetSlot { .. } => {}
        Block::Math { tex } => out.push_str(tex),
        Block::Code { raw, .. } => out.push_str(raw),
        Block::List { items, .. } => {
            for item in items {
                for b in &item.blocks { block_plain(b, out); out.push(' ') }
            }
        }
        Block::Quote { blocks } | Block::Callout { blocks, .. } | Block::Footnote { blocks, .. } => {
            for b in blocks { block_plain(b, out); out.push(' ') }
        }
        Block::Details { summary, blocks, .. } => {
            inlines_plain(summary, out);
            out.push(' ');
            for b in blocks { block_plain(b, out); out.push(' ') }
        }
        Block::Table { header, rows, .. } => {
            for cell in header { inlines_plain(cell, out); out.push(' ') }
            for row in rows {
                for cell in row { inlines_plain(cell, out); out.push(' ') }
            }
        }
    }
}

// ---- Single persistent background syntax-highlighter worker

struct HighlightJob {
    lang: String,
    raw: String,
    epoch: Option<u64>,
    reply: async_channel::Sender<Vec<Vec<TokenRun>>>,
}

enum HighlightReq {
    WarmUp,
    Job(HighlightJob),
}

/// Monotonic generation bumped on every preview render so stale queued highlight jobs skip immediately
static PANE_EPOCH: AtomicU64 = AtomicU64::new(0);

fn highlight_worker() -> &'static mpsc::Sender<HighlightReq> {
    static TX: OnceLock<mpsc::Sender<HighlightReq>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<HighlightReq>();
        let _ = std::thread::Builder::new()
            .name("md-highlight".into())
            .spawn(move || {
                while let Ok(req) = rx.recv() {
                    match req {
                        HighlightReq::WarmUp => markdown_reformed::highlight::warm_up(),
                        HighlightReq::Job(job) => {
                            if let Some(ep) = job.epoch && PANE_EPOCH.load(Ordering::Relaxed) != ep {
                                continue;
                            }
                            if job.reply.is_closed() {
                                continue;
                            }
                            let lines = highlight_lines_cached(&job.raw, &job.lang);
                            let _ = job.reply.send_blocking(lines);
                        }
                    }
                }
            });
        tx
    })
}

fn strip_final_newline(raw: &str) -> &str {
    raw.strip_suffix("\r\n").or_else(|| raw.strip_suffix('\n')).unwrap_or(raw)
}

fn apply_find_to_code(code_text: &str, attrs: &pango::AttrList, find: &[String]) {
    if find.is_empty() { return }
    let (fr, fg, fb) = role_rgb("on-tertiary-container");
    let (br, bg, bb) = role_rgb("tertiary-container");
    let mut offset = 0usize;
    while offset < code_text.len() {
        let Some((at, end)) = place(&code_text[offset..], find) else { break };
        let (s, e) = (offset + at, offset + end);
        insert_attr(attrs, pango::AttrColor::new_foreground(fr, fg, fb).into(), s, e);
        insert_attr(attrs, pango::AttrColor::new_background(br, bg, bb).into(), s, e);
        insert_attr(attrs, pango::AttrInt::new_weight(pango::Weight::Bold).into(), s, e);
        offset = e;
    }
}

fn build_code_attrs(lines: &[Vec<TokenRun>], dark: bool, find: &[String]) -> (String, pango::AttrList) {
    let mut code_text = String::new();
    let attrs = pango::AttrList::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 { code_text.push('\n') }
        for run in line {
            let start = code_text.len();
            code_text.push_str(&run.text);
            let end = code_text.len();
            let look = code_colors::look(run.token);
            let (r, g, b) = parse_hex(look.color(dark));
            insert_attr(&attrs, pango::AttrColor::new_foreground(r, g, b).into(), start, end);
            if look.bold { insert_attr(&attrs, pango::AttrInt::new_weight(pango::Weight::Bold).into(), start, end) }
            if look.italic { insert_attr(&attrs, pango::AttrInt::new_style(pango::Style::Italic).into(), start, end) }
        }
    }
    apply_find_to_code(&code_text, &attrs, find);
    (code_text, attrs)
}

// ---- Off-thread local image dimension cache

thread_local! {
    /// Cached `(width, height)` for allowlisted local image paths so re-opening a note needs zero disk I/O
    static IMAGE_DIMS: RefCell<HashMap<PathBuf, (i32, i32)>> = RefCell::new(HashMap::new());
}

fn fit_image_size(pane_width: i32, w: i32, h: i32) -> (i32, i32) {
    let room = f64::from((pane_width - 64).max(120));
    let scale = (room / f64::from(w.max(1))).min(MAX_IMAGE_HEIGHT / f64::from(h.max(1))).min(1.0);
    (((f64::from(w) * scale) as i32).max(1), ((f64::from(h) * scale) as i32).max(1))
}

fn disarmed_image_chip(alt: &str) -> gtk4::Widget {
    let chip = gtk4::Box::builder().css_classes(["md-disarmed-image"]).spacing(6).halign(gtk4::Align::Start).build();
    chip.append(&gtk4::Label::builder().label("󰋩").css_classes(["md-disarmed-icon"]).build());
    let label = if alt.trim().is_empty() { "Image" } else { alt.trim() };
    chip.append(&gtk4::Label::builder().label(label).ellipsize(pango::EllipsizeMode::End).max_width_chars(48).build());
    chip.upcast()
}

fn resolve_image_in<'a>(map: &'a BTreeMap<String, PathBuf>, url: Option<&str>) -> Option<&'a Path> {
    let key = url?;
    if let Some(p) = map.get(key) { return Some(p.as_path()) }
    let trimmed = key.trim_start_matches("./");
    if let Some(p) = map.get(trimmed) { return Some(p.as_path()) }
    let decoded = trimmed.replace("%20", " ");
    map.get(&decoded).map(PathBuf::as_path)
}

// ---- Streaming chunks & layout estimation

enum Chunk {
    Block {
        block: Block,
        est_height: f64,
        widget_cost: usize,
    },
    ListSlice {
        shared_box: Rc<RefCell<Option<gtk4::Box>>>,
        start: Option<u64>,
        tight: bool,
        items: Vec<ListItem>,
        est_height: f64,
        widget_cost: usize,
    },
    TableStart {
        shared_grid: Rc<RefCell<Option<gtk4::Grid>>>,
        alignments: Vec<Alignment>,
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
        total_rows: usize,
        est_height: f64,
        widget_cost: usize,
    },
    TableRows {
        shared_grid: Rc<RefCell<Option<gtk4::Grid>>>,
        alignments: Vec<Alignment>,
        row_offset: usize,
        rows: Vec<Vec<Vec<Inline>>>,
        total_rows: usize,
        est_height: f64,
        widget_cost: usize,
    },
}

impl Chunk {
    fn est_height(&self) -> f64 {
        match self {
            Self::Block { est_height, .. }
            | Self::ListSlice { est_height, .. }
            | Self::TableStart { est_height, .. }
            | Self::TableRows { est_height, .. } => *est_height,
        }
    }

    fn widget_cost(&self) -> usize {
        match self {
            Self::Block { widget_cost, .. }
            | Self::ListSlice { widget_cost, .. }
            | Self::TableStart { widget_cost, .. }
            | Self::TableRows { widget_cost, .. } => *widget_cost,
        }
    }
}

fn inlines_stats(inlines: &[Inline]) -> (usize, usize, usize) {
    let (mut chars, mut inline_math, mut display_math) = (0usize, 0usize, 0usize);
    for inline in inlines {
        match inline {
            Inline::Text { text } | Inline::Code { text } => chars += text.chars().count(),
            Inline::Math { .. } => {
                chars += 6;
                inline_math += 1;
            }
            Inline::DisplayMath { .. } => display_math += 1,
            Inline::SoftBreak => chars += 1,
            Inline::HardBreak => chars += 40,
            Inline::Strong { content }
            | Inline::Emphasis { content }
            | Inline::Strike { content }
            | Inline::Highlight { content }
            | Inline::Link { content, .. } => {
                let (c, m, d) = inlines_stats(content);
                chars += c;
                inline_math += m;
                display_math += d;
            }
            Inline::Tag { name } => chars += name.chars().count() + 2,
            Inline::Image { alt, .. } => chars += alt.chars().count() + 4,
            Inline::FootnoteRef { .. } => chars += 2,
        }
    }
    (chars, inline_math, display_math)
}

fn estimate_table_rows_height(rows: &[Vec<Vec<Inline>>], cols: usize, chars_per_line: f64) -> f64 {
    let col_chars = ((chars_per_line - cols as f64 * 2.0) / cols.max(1) as f64).max(8.0);
    rows.iter()
        .map(|row| {
            let max_chars = row.iter().map(|cell| inlines_stats(cell).0).max().unwrap_or(1);
            let lines = (max_chars as f64 / col_chars).ceil().max(1.0);
            (lines * 23.0 + 17.0).clamp(36.0, 140.0)
        })
        .sum()
}

fn estimate_block(
    block: &Block,
    metrics: Metrics,
    chars_per_line: f64,
    line_h: f64,
    images_map: &BTreeMap<String, PathBuf>,
) -> (f64, usize) {
    match block {
        Block::WidgetSlot { .. } => (0.0, 0),
        Block::Heading { level, content } => {
            let (chars, math, _) = inlines_stats(content);
            let h_px = f64::from(metrics.heading(*level));
            let h_chars = (chars_per_line * (f64::from(metrics.prose()) / h_px)).max(14.0);
            let lines = (chars as f64 / h_chars).ceil().max(1.0);
            (lines * h_px * 1.22 + 30.0, 1 + math)
        }
        Block::Paragraph { content } => {
            if let [Inline::Image { url, .. }] = content.as_slice() {
                return if resolve_image_in(images_map, url.as_deref()).is_some() {
                    (MAX_IMAGE_HEIGHT + 28.0, 2)
                } else {
                    (38.0, 1)
                };
            }
            let (chars, math, display_math) = inlines_stats(content);
            let lines = (chars as f64 / chars_per_line).ceil().max(1.0);
            (lines * line_h + 15.0 + display_math as f64 * 76.0, 1 + math + display_math * 2)
        }
        Block::Rule => (58.0, 1),
        Block::Math { .. } => (76.0, 2),
        Block::Code { raw, .. } => {
            let lines = strip_final_newline(raw).split('\n').count().max(1) as f64;
            (lines * (f64::from(metrics.code()) * 1.65) + 60.0, 2)
        }
        Block::List { items, .. } => {
            let (h, c) = estimate_list_items(items, metrics, chars_per_line, line_h, images_map);
            (h + 14.0, c)
        }
        Block::Quote { blocks } | Block::Callout { blocks, .. } | Block::Footnote { blocks, .. } => {
            let (mut h, mut c) = (42.0, 1usize);
            for child in blocks {
                let (ch, cc) = estimate_block(child, metrics, (chars_per_line - 6.0).max(16.0), line_h, images_map);
                h += ch;
                c += cc;
            }
            (h, c)
        }
        Block::Details { open, blocks, .. } => {
            let (mut h, mut c) = (52.0, 1usize);
            for child in blocks {
                let (ch, cc) = estimate_block(child, metrics, (chars_per_line - 6.0).max(16.0), line_h, images_map);
                if *open { h += ch }
                c += cc;
            }
            (h, c)
        }
        Block::Table { header, rows, .. } => {
            let cols = header.len().max(rows.first().map_or(1, Vec::len)).max(1);
            let cells = cols + rows.len() * cols;
            (76.0 + estimate_table_rows_height(rows, cols, chars_per_line), (cells / 3).max(2))
        }
    }
}

fn estimate_list_items(
    items: &[ListItem],
    metrics: Metrics,
    chars_per_line: f64,
    line_h: f64,
    images_map: &BTreeMap<String, PathBuf>,
) -> (f64, usize) {
    let inner_chars = (chars_per_line - 6.0).max(16.0);
    let (mut h, mut c) = (0.0, 0usize);
    for item in items {
        let mut item_h = 0.0;
        let mut item_c = 0usize;
        for b in &item.blocks {
            let (bh, bc) = estimate_block(b, metrics, inner_chars, line_h, images_map);
            item_h += bh;
            item_c += bc;
        }
        h += item_h.max(line_h + 12.0) + 6.0;
        c += item_c.max(1);
    }
    (h, c.max(1))
}

fn list_item_matches(item: &ListItem, find: &[String]) -> bool {
    let mut plain = String::new();
    for b in &item.blocks {
        block_plain(b, &mut plain);
        plain.push(' ');
    }
    place(&plain, find).is_some()
}

fn table_row_matches(row: &[Vec<Inline>], find: &[String]) -> bool {
    let mut plain = String::new();
    for cell in row {
        inlines_plain(cell, &mut plain);
        plain.push(' ');
    }
    place(&plain, find).is_some()
}

/// Flatten parsed top-level blocks into viewport-streamable chunks and locate the first `find` chunk.
fn flatten_blocks(
    blocks: Vec<Block>,
    metrics: Metrics,
    pane_width: i32,
    wide: bool,
    find: &[String],
    images_map: &BTreeMap<String, PathBuf>,
) -> (Vec<Chunk>, Option<usize>) {
    let content_w = f64::from((pane_width - 56).max(240));
    let char_w = f64::from(metrics.prose()) * 0.56;
    let chars_per_line = (content_w / char_w).max(24.0);
    let line_h = f64::from(metrics.prose()) * if wide { 1.60 } else { 1.56 };

    let mut chunks = Vec::with_capacity(blocks.len());
    let mut found_chunk_idx = None;
    let mut plain_buf = String::new();

    for block in blocks {
        match block {
            Block::WidgetSlot { .. } => continue,
            Block::List { start, tight, items } if items.len() > LIST_CHUNK_ITEMS => {
                let shared_box = Rc::new(RefCell::new(None));
                let mut iter = items.into_iter();
                let mut offset = 0usize;
                loop {
                    let slice: Vec<ListItem> = iter.by_ref().take(LIST_CHUNK_ITEMS).collect();
                    if slice.is_empty() { break }
                    let count = slice.len();
                    if !find.is_empty() && found_chunk_idx.is_none() && slice.iter().any(|it| list_item_matches(it, find)) {
                        found_chunk_idx = Some(chunks.len());
                    }
                    let (mut est_height, widget_cost) = estimate_list_items(&slice, metrics, chars_per_line, line_h, images_map);
                    if offset == 0 { est_height += 14.0 }
                    chunks.push(Chunk::ListSlice {
                        shared_box: Rc::clone(&shared_box),
                        start: start.map(|first| first + offset as u64),
                        tight,
                        items: slice,
                        est_height,
                        widget_cost,
                    });
                    offset += count;
                }
            }
            Block::Table { alignments, header, rows } => {
                let cols = header.len().max(rows.first().map_or(1, Vec::len)).max(1);
                let rows_per_chunk = (TABLE_CHUNK_TARGET_CELLS / cols).clamp(4, TABLE_CHUNK_MAX_ROWS);
                if rows.len() > rows_per_chunk {
                    let total_rows = rows.len();
                    let shared_grid = Rc::new(RefCell::new(None));
                    let mut iter = rows.into_iter();
                    let first_rows: Vec<Vec<Vec<Inline>>> = iter.by_ref().take(rows_per_chunk).collect();
                    let first_len = first_rows.len();
                    if !find.is_empty() && found_chunk_idx.is_none() {
                        plain_buf.clear();
                        for cell in &header {
                            inlines_plain(cell, &mut plain_buf);
                            plain_buf.push(' ');
                        }
                        if place(&plain_buf, find).is_some() || first_rows.iter().any(|r| table_row_matches(r, find)) {
                            found_chunk_idx = Some(chunks.len());
                        }
                    }
                    let first_cells = cols + first_len * cols;
                    let first_est_h = 76.0 + estimate_table_rows_height(&first_rows, cols, chars_per_line);
                    chunks.push(Chunk::TableStart {
                        shared_grid: Rc::clone(&shared_grid),
                        alignments: alignments.clone(),
                        header,
                        rows: first_rows,
                        total_rows,
                        est_height: first_est_h,
                        widget_cost: (first_cells / 3).max(2),
                    });
                    let mut row_offset = first_len;
                    loop {
                        let slice: Vec<Vec<Vec<Inline>>> = iter.by_ref().take(rows_per_chunk).collect();
                        if slice.is_empty() { break }
                        let count = slice.len();
                        if !find.is_empty() && found_chunk_idx.is_none() && slice.iter().any(|r| table_row_matches(r, find)) {
                            found_chunk_idx = Some(chunks.len());
                        }
                        let slice_est_h = estimate_table_rows_height(&slice, cols, chars_per_line);
                        chunks.push(Chunk::TableRows {
                            shared_grid: Rc::clone(&shared_grid),
                            alignments: alignments.clone(),
                            row_offset,
                            rows: slice,
                            total_rows,
                            est_height: slice_est_h,
                            widget_cost: ((count * cols) / 3).max(1),
                        });
                        row_offset += count;
                    }
                } else {
                    if !find.is_empty() && found_chunk_idx.is_none() {
                        plain_buf.clear();
                        block_plain(&Block::Table { alignments: alignments.clone(), header: header.clone(), rows: rows.clone() }, &mut plain_buf);
                        if place(&plain_buf, find).is_some() {
                            found_chunk_idx = Some(chunks.len());
                        }
                    }
                    let block = Block::Table { alignments, header, rows };
                    let (est_height, widget_cost) = estimate_block(&block, metrics, chars_per_line, line_h, images_map);
                    chunks.push(Chunk::Block { block, est_height, widget_cost });
                }
            }
            other => {
                if !find.is_empty() && found_chunk_idx.is_none() {
                    plain_buf.clear();
                    block_plain(&other, &mut plain_buf);
                    if place(&plain_buf, find).is_some() {
                        found_chunk_idx = Some(chunks.len());
                    }
                }
                let (est_height, widget_cost) = estimate_block(&other, metrics, chars_per_line, line_h, images_map);
                chunks.push(Chunk::Block { block: other, est_height, widget_cost });
            }
        }
    }
    (chunks, found_chunk_idx)
}

// ---- Block renderer

struct Renderer {
    metrics: Metrics,
    width: i32,
    find: Vec<String>,
    images_map: BTreeMap<String, PathBuf>,
    images: Images,
    lang: Lang,
    dark: bool,
    turn: Option<(Rc<Cell<u64>>, u64)>,
    epoch: Option<u64>,
}

impl Renderer {
    fn new(opts: &Options, images: &Images, source: &str, turn: Option<(Rc<Cell<u64>>, u64)>, epoch: Option<u64>) -> Self {
        Self {
            metrics: Metrics::for_width(opts.wide),
            width: opts.width,
            find: opts.find.clone(),
            images_map: opts.images.clone(),
            images: images.clone(),
            lang: detect_lang(source),
            dark: is_dark(),
            turn,
            epoch,
        }
    }

    fn resolve_image(&self, url: Option<&str>) -> Option<&Path> {
        resolve_image_in(&self.images_map, url)
    }

    fn render_chunk(&self, container: &gtk4::Box, chunk: &Chunk, want_match: bool) -> Option<gtk4::Widget> {
        match chunk {
            Chunk::Block { block, .. } => {
                let w = self.render_block(block, true, false, 0)?;
                container.append(&w);
                want_match.then_some(w)
            }
            Chunk::ListSlice { shared_box, start, tight, items, .. } => {
                let list_box = {
                    let mut guard = shared_box.borrow_mut();
                    if let Some(existing) = guard.as_ref() {
                        existing.clone()
                    } else {
                        let classes: &[&str] = if *tight { &["md-list", "md-list-tight"] } else { &["md-list"] };
                        let created = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(classes).build();
                        container.append(&created);
                        *guard = Some(created.clone());
                        created
                    }
                };
                let mut matched = None;
                let mut first_row = None;
                for (idx, item) in items.iter().enumerate() {
                    let row = self.render_list_item(*start, idx, item, 0);
                    if first_row.is_none() {
                        first_row = Some(row.clone().upcast::<gtk4::Widget>());
                    }
                    if want_match && matched.is_none() && list_item_matches(item, &self.find) {
                        matched = Some(row.clone().upcast::<gtk4::Widget>());
                    }
                    list_box.append(&row);
                }
                if want_match { matched.or(first_row).or_else(|| Some(list_box.upcast())) } else { None }
            }
            Chunk::TableStart { shared_grid, alignments, header, rows, total_rows, .. } => {
                let grid = gtk4::Grid::builder().css_classes(["md-table"]).hexpand(true).build();
                self.attach_table_header(&grid, alignments, header);
                let matched_cell = self.attach_table_rows(&grid, alignments, 0, rows, *total_rows, want_match);
                *shared_grid.borrow_mut() = Some(grid.clone());
                let frame = TableFrame::new(&grid);
                container.append(&frame);
                if want_match { matched_cell.or_else(|| Some(frame.upcast())) } else { None }
            }
            Chunk::TableRows { shared_grid, alignments, row_offset, rows, total_rows, .. } => {
                let grid = shared_grid.borrow().clone()?;
                self.attach_table_rows(&grid, alignments, *row_offset, rows, *total_rows, want_match)
            }
        }
    }

    fn render_block(&self, block: &Block, justify_para: bool, in_callout: bool, list_depth: usize) -> Option<gtk4::Widget> {
        match block {
            Block::WidgetSlot { .. } => None,
            Block::Heading { level, content } => {
                let px = self.metrics.heading(*level);
                let mut b = InlineBuilder::new(&self.find, None, px, self.metrics.code(), self.dark);
                b.push_inlines(content, InlineStyle::default());
                let class = match level { 1 => "md-h1", 2 => "md-h2", 3 => "md-h3", 4 => "md-h4", _ => "md-h5" };
                Some(b.finish(&["md-heading", class], false, gtk4::Justification::Left, 0.0))
            }
            Block::Paragraph { content } => Some(self.render_paragraph(content, justify_para, in_callout)),
            Block::Rule => {
                let rule = gtk4::Box::builder().css_classes(["md-hr"]).height_request(2).width_request(120).halign(gtk4::Align::Center).build();
                Some(rule.upcast())
            }
            Block::Math { tex } => Some(self.render_display_math(tex)),
            Block::Code { lang, raw, lines } => Some(self.render_code(lang, raw, lines)),
            Block::List { start, tight, items } => Some(self.render_list(*start, *tight, items, list_depth)),
            Block::Quote { blocks } => {
                let box_ = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["md-quote"]).build();
                for child in blocks {
                    if let Some(w) = self.render_block(child, false, false, list_depth) { box_.append(&w) }
                }
                Some(box_.upcast())
            }
            Block::Callout { kind, title, blocks } => {
                let kind_class = match kind {
                    CalloutKind::Caution => "md-callout-caution",
                    _ => "md-callout-accent",
                };
                let box_ = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["md-callout", kind_class]).build();
                let head = gtk4::Label::builder().label(title.to_uppercase()).css_classes(["md-callout-title"]).xalign(0.0).build();
                box_.append(&head);
                let body = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["md-callout-body"]).build();
                for child in blocks {
                    if let Some(w) = self.render_block(child, false, true, list_depth) { body.append(&w) }
                }
                box_.append(&body);
                Some(box_.upcast())
            }
            Block::Details { open, summary, blocks } => Some(self.render_details(*open, summary, blocks, list_depth)),
            Block::Table { alignments, header, rows } => Some(self.render_table(alignments, header, rows)),
            Block::Footnote { number, blocks, .. } => {
                let row = gtk4::Box::builder().css_classes(["md-footnote"]).spacing(8).build();
                let num = gtk4::Label::builder().label(format!("{number}.")).css_classes(["md-footnote-num"]).valign(gtk4::Align::Start).build();
                let col = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).hexpand(true).build();
                for child in blocks {
                    if let Some(w) = self.render_block(child, false, true, list_depth) { col.append(&w) }
                }
                row.append(&num);
                row.append(&col);
                Some(row.upcast())
            }
        }
    }

    fn render_paragraph(&self, content: &[Inline], justify: bool, in_callout: bool) -> gtk4::Widget {
        // Standalone image paragraph
        if let [Inline::Image { url, alt }] = content {
            return self.render_image_block(url.as_deref(), alt);
        }
        // Paragraph containing `$$…$$` display math splits into prose + display card + prose (matching viewer.css)
        if content.iter().any(|i| matches!(i, Inline::DisplayMath { .. })) {
            let col = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["md-p-group"]).build();
            let mut seg = Vec::new();
            for item in content {
                if let Inline::DisplayMath { tex } = item {
                    if !seg.is_empty() && !is_whitespace_only(&seg) {
                        col.append(&self.render_inline_paragraph(&seg, justify, in_callout));
                    }
                    seg.clear();
                    col.append(&self.render_display_math(tex));
                } else {
                    seg.push(item.clone());
                }
            }
            if !seg.is_empty() && !is_whitespace_only(&seg) {
                col.append(&self.render_inline_paragraph(&seg, justify, in_callout));
            }
            return col.upcast();
        }
        self.render_inline_paragraph(content, justify, in_callout)
    }

    fn render_inline_paragraph(&self, content: &[Inline], justify: bool, in_callout: bool) -> gtk4::Widget {
        let px = if in_callout { self.metrics.callout_body() } else { self.metrics.prose() };
        let mut b = InlineBuilder::new(&self.find, justify.then_some(self.lang), px, self.metrics.code(), self.dark);
        b.push_inlines(content, InlineStyle::default());
        let classes: &[&str] = if in_callout { &["md-p", "md-p-callout"] } else { &["md-p"] };
        b.finish(classes, justify, gtk4::Justification::Left, 0.0)
    }

    fn render_image_block(&self, url: Option<&str>, alt: &str) -> gtk4::Widget {
        let Some(path) = self.resolve_image(url) else {
            return disarmed_image_chip(alt);
        };
        if let Some((w, h)) = IMAGE_DIMS.with_borrow(|map| map.get(path).copied()) {
            let size = fit_image_size(self.width, w, h);
            let frame = gtk4::Overlay::builder()
                .css_classes(["photo", "md-image-frame"])
                .child(&gtk4::Box::default())
                .overflow(gtk4::Overflow::Hidden)
                .halign(gtk4::Align::Center)
                .width_request(size.0)
                .height_request(size.1)
                .build();
            let picture = gtk4::Picture::builder().content_fit(gtk4::ContentFit::Cover).build();
            frame.add_overlay(&picture);
            let holder = gtk4::Box::builder().css_classes(["md-image"]).halign(gtk4::Align::Center).build();
            holder.append(&frame);
            self.images.show(path, &picture, Some(size));
            return holder.upcast();
        }
        // Probe image dimensions off-thread so Frame #1 never blocks on disk I/O
        let room = (self.width - 64).max(120);
        let placeholder_w = room.min(360);
        let placeholder_h = ((f64::from(placeholder_w) * 9.0 / 16.0) as i32).min(MAX_IMAGE_HEIGHT as i32).max(120);
        let frame = gtk4::Overlay::builder()
            .css_classes(["photo", "md-image-frame"])
            .child(&gtk4::Box::default())
            .overflow(gtk4::Overflow::Hidden)
            .halign(gtk4::Align::Center)
            .width_request(placeholder_w)
            .height_request(placeholder_h)
            .build();
        let picture = gtk4::Picture::builder().content_fit(gtk4::ContentFit::Cover).build();
        frame.add_overlay(&picture);
        let holder = gtk4::Box::builder().css_classes(["md-image"]).halign(gtk4::Align::Center).build();
        holder.append(&frame);

        let path_buf = path.to_path_buf();
        let alt_owned = alt.to_string();
        let pane_width = self.width;
        let images = self.images.clone();
        let turn = self.turn.clone();
        let weak_holder = holder.downgrade();
        let weak_frame = frame.downgrade();
        let weak_picture = picture.downgrade();
        glib::spawn_future_local(async move {
            let probe_path = path_buf.clone();
            let dims = gio::spawn_blocking(move || gdk_pixbuf::Pixbuf::file_info(&probe_path).map(|(_, w, h)| (w, h)))
                .await
                .ok()
                .flatten();
            if let Some(dims) = dims {
                IMAGE_DIMS.with_borrow_mut(|map| {
                    if map.len() >= MAX_IMAGE_DIMS_CACHE {
                        map.clear();
                    }
                    map.insert(path_buf.clone(), dims);
                });
            }
            if let Some((ref t, expected)) = turn && t.get() != expected {
                return;
            }
            let (Some(holder), Some(frame), Some(picture)) = (
                weak_holder.upgrade(),
                weak_frame.upgrade(),
                weak_picture.upgrade(),
            ) else {
                return;
            };
            if let Some((w, h)) = dims {
                let size = fit_image_size(pane_width, w, h);
                frame.set_size_request(size.0, size.1);
                images.show(&path_buf, &picture, Some(size));
            } else {
                holder.remove(&frame);
                holder.set_halign(gtk4::Align::Start);
                holder.append(&disarmed_image_chip(&alt_owned));
            }
        });
        holder.upcast()
    }

    fn render_display_math(&self, tex: &str) -> gtk4::Widget {
        let card = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["md-math-display"]).build();
        if let Some(layout) = layout_math(tex, true) {
            let built = BuiltMath::build(&layout, self.metrics.display_math());
            let widget = MathWidget::new(built);
            let scroll = gtk4::ScrolledWindow::builder()
                .child(&widget)
                .hscrollbar_policy(gtk4::PolicyType::Automatic)
                .vscrollbar_policy(gtk4::PolicyType::Never)
                .propagate_natural_height(true)
                .focusable(false)
                .build();
            card.append(&scroll);
        } else {
            let fallback = gtk4::Label::builder()
                .label(tex)
                .css_classes(["md-math-fallback"])
                .xalign(0.5)
                .hexpand(true)
                .max_width_chars(0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .build();
            card.append(&fallback);
        }
        card.upcast()
    }

    fn render_code(&self, lang: &str, raw: &str, lines: &[Vec<TokenRun>]) -> gtk4::Widget {
        let cached = if lines.is_empty() { try_cached_lines(raw, lang) } else { None };
        let resolved = cached.as_deref().unwrap_or(lines);
        let plain_raw = strip_final_newline(raw);
        let line_count = if resolved.is_empty() {
            plain_raw.split('\n').count().max(1)
        } else {
            resolved.len().max(1)
        };
        let gutter_text: String = (1..=line_count).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        let gutter = gtk4::Label::builder()
            .label(&gutter_text)
            .css_classes(["md-code-gutter"])
            .xalign(1.0)
            .yalign(0.0)
            .valign(gtk4::Align::Start)
            .build();

        let code = gtk4::Label::builder().css_classes(["md-code-text"]).xalign(0.0).yalign(0.0).selectable(false).build();
        if !resolved.is_empty() {
            let (code_text, attrs) = build_code_attrs(resolved, self.dark, &self.find);
            code.set_text(&code_text);
            code.set_attributes(Some(&attrs));
        } else {
            // Cache miss: render plain monospace immediately on Frame #1 and highlight off-thread
            let attrs = pango::AttrList::new();
            apply_find_to_code(plain_raw, &attrs, &self.find);
            code.set_text(plain_raw);
            if !self.find.is_empty() {
                code.set_attributes(Some(&attrs));
            }
            let (reply_tx, reply_rx) = async_channel::bounded(1);
            let _ = highlight_worker().send(HighlightReq::Job(HighlightJob {
                lang: lang.to_string(),
                raw: raw.to_string(),
                epoch: self.epoch,
                reply: reply_tx,
            }));
            let weak_code = code.downgrade();
            let weak_gutter = gutter.downgrade();
            let turn = self.turn.clone();
            let dark = self.dark;
            let find = self.find.clone();
            glib::spawn_future_local(async move {
                let Ok(lines) = reply_rx.recv().await else { return };
                if let Some((ref t, expected)) = turn && t.get() != expected {
                    return;
                }
                let Some(code) = weak_code.upgrade() else { return };
                let (code_text, attrs) = build_code_attrs(&lines, dark, &find);
                if code.text().as_str() != code_text {
                    code.set_text(&code_text);
                }
                code.set_attributes(Some(&attrs));
                if let Some(gutter) = weak_gutter.upgrade() {
                    let new_count = lines.len().max(1);
                    if new_count != line_count {
                        let text: String = (1..=new_count).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
                        gutter.set_text(&text);
                    }
                }
            });
        }

        let scroll = gtk4::ScrolledWindow::builder()
            .child(&code)
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .hexpand(true)
            .focusable(false)
            .build();

        let body = gtk4::Box::builder().css_classes(["md-code-body"]).build();
        body.append(&gutter);
        body.append(&scroll);

        let copy = gtk4::Button::builder()
            .label("Copy")
            .css_classes(["md-code-copy"])
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::Start)
            .focusable(false)
            .build();
        let raw_owned = raw.to_string();
        copy.connect_clicked(move |btn| {
            btn.display().clipboard().set_text(&raw_owned);
            btn.set_label("Copied");
            let weak = btn.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                if let Some(b) = weak.upgrade() { b.set_label("Copy") }
            });
        });

        let overlay = gtk4::Overlay::builder().css_classes(["md-code-block"]).child(&body).overflow(gtk4::Overflow::Hidden).build();
        overlay.add_overlay(&copy);
        overlay.upcast()
    }

    fn render_list_item(&self, start: Option<u64>, idx: usize, item: &ListItem, depth: usize) -> gtk4::Box {
        let row = gtk4::Box::builder().css_classes(["md-li"]).spacing(8).build();
        let marker = gtk4::Label::builder().valign(gtk4::Align::Start).xalign(1.0).build();
        match (item.checked, start) {
            (Some(done), _) => {
                marker.set_text(if done { "󰄲" } else { "󰄱" });
                marker.set_css_classes(if done { &["md-task", "md-task-done"] } else { &["md-task"] });
                marker.set_width_request(20);
            }
            (None, Some(first)) => {
                marker.set_text(&format!("{}.", first + idx as u64));
                marker.set_css_classes(&["md-list-num"]);
                marker.set_width_request(22);
            }
            (None, None) => {
                let bullet = match depth { 0 => "•", 1 => "◦", _ => "▪" };
                marker.set_text(bullet);
                marker.set_css_classes(&["md-list-bullet"]);
                marker.set_width_request(18);
            }
        }
        let content = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["md-li-body"]).hexpand(true).build();
        for child in &item.blocks {
            if let Some(w) = self.render_block(child, false, false, depth + 1) { content.append(&w) }
        }
        row.append(&marker);
        row.append(&content);
        row
    }

    fn render_list(&self, start: Option<u64>, tight: bool, items: &[ListItem], depth: usize) -> gtk4::Widget {
        let classes: &[&str] = if depth == 0 {
            if tight { &["md-list", "md-list-tight"] } else { &["md-list"] }
        } else {
            &["md-list", "md-list-nested"]
        };
        let list = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(classes).build();
        for (idx, item) in items.iter().enumerate() {
            list.append(&self.render_list_item(start, idx, item, depth));
        }
        list.upcast()
    }

    fn render_details(&self, open: bool, summary: &[Inline], blocks: &[Block], depth: usize) -> gtk4::Widget {
        let card = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["md-details"]).build();
        let arrow = gtk4::Label::builder().label(if open { "▾" } else { "▸" }).css_classes(["md-details-arrow"]).valign(gtk4::Align::Start).build();
        let mut b = InlineBuilder::new(&self.find, None, self.metrics.prose(), self.metrics.code(), self.dark);
        b.push_inlines(summary, InlineStyle { bold: true, ..InlineStyle::default() });
        let summary_w = b.finish(&["md-details-summary-text"], false, gtk4::Justification::Left, 0.0);

        let head = gtk4::Box::builder().css_classes(["md-details-summary"]).spacing(6).build();
        head.append(&arrow);
        head.append(&summary_w);

        let body = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(["md-details-body"]).visible(open).build();
        for child in blocks {
            if let Some(w) = self.render_block(child, false, false, depth) { body.append(&w) }
        }

        let is_open = Rc::new(Cell::new(open));
        let click = gtk4::GestureClick::new();
        click.connect_released(glib::clone!(#[weak] body, #[weak] arrow, move |_, _, _, _| {
            let next = !is_open.get();
            is_open.set(next);
            body.set_visible(next);
            arrow.set_label(if next { "▾" } else { "▸" });
        }));
        head.add_controller(click);
        head.set_cursor_from_name(Some("pointer"));

        card.append(&head);
        card.append(&body);
        card.upcast()
    }

    fn table_cell_align(alignments: &[Alignment], col: usize) -> (gtk4::Justification, f32) {
        match alignments.get(col).copied().unwrap_or(Alignment::None) {
            Alignment::Center => (gtk4::Justification::Center, 0.5f32),
            Alignment::Right => (gtk4::Justification::Right, 1.0f32),
            _ => (gtk4::Justification::Left, 0.0f32),
        }
    }

    fn attach_table_header(&self, grid: &gtk4::Grid, alignments: &[Alignment], header: &[Vec<Inline>]) {
        for (x, cell) in header.iter().enumerate() {
            let (just, xa) = Self::table_cell_align(alignments, x);
            let mut b = InlineBuilder::new(&self.find, None, self.metrics.rem * 0.82, self.metrics.code() * 0.82, self.dark);
            b.push_inlines(cell, InlineStyle::default());
            // Uppercase header text while keeping inline structure; single-line so Grid never stacks characters
            let w = b.finish_with(&["md-th"], false, just, xa, false, -1);
            if let Ok(lbl) = w.clone().downcast::<gtk4::Label>() {
                let upper = lbl.text().to_uppercase();
                // Only replace text when byte length matches so attribute offsets stay exact
                if upper.len() == lbl.text().len() { lbl.set_text(&upper) }
            }
            w.set_valign(gtk4::Align::Fill);
            grid.attach(&w, x as i32, 0, 1, 1);
        }
    }

    fn attach_table_rows(
        &self,
        grid: &gtk4::Grid,
        alignments: &[Alignment],
        row_offset: usize,
        rows: &[Vec<Vec<Inline>>],
        total_rows: usize,
        want_match: bool,
    ) -> Option<gtk4::Widget> {
        let last_row = total_rows.saturating_sub(1);
        let mut matched = None;
        let mut first_cell = None;
        for (idx, row) in rows.iter().enumerate() {
            let y = row_offset + idx;
            let row_has_find = want_match && matched.is_none() && table_row_matches(row, &self.find);
            let classes: &[&str] = if y == last_row { &["md-td", "md-td-last"] } else { &["md-td"] };
            for (x, cell) in row.iter().enumerate() {
                let (just, xa) = Self::table_cell_align(alignments, x);
                let mut b = InlineBuilder::new(&self.find, None, self.metrics.table_cell(), self.metrics.code(), self.dark);
                b.push_inlines(cell, InlineStyle::default());
                let w = b.finish_with(classes, false, just, xa, true, 36);
                w.set_valign(gtk4::Align::Fill);
                if first_cell.is_none() {
                    first_cell = Some(w.clone());
                }
                if row_has_find && matched.is_none() {
                    matched = Some(w.clone());
                }
                grid.attach(&w, x as i32, (y + 1) as i32, 1, 1);
            }
        }
        if want_match { matched.or(first_cell) } else { None }
    }

    fn render_table(&self, alignments: &[Alignment], header: &[Vec<Inline>], rows: &[Vec<Vec<Inline>>]) -> gtk4::Widget {
        let grid = gtk4::Grid::builder().css_classes(["md-table"]).hexpand(true).build();
        self.attach_table_header(&grid, alignments, header);
        self.attach_table_rows(&grid, alignments, 0, rows, rows.len(), false);
        TableFrame::new(&grid).upcast()
    }
}

fn is_whitespace_only(inlines: &[Inline]) -> bool {
    inlines.iter().all(|i| match i {
        Inline::Text { text } => text.trim().is_empty(),
        Inline::SoftBreak | Inline::HardBreak => true,
        _ => false,
    })
}

/// Pre-warms the syntax highlighter on the background highlighter worker thread so opening a Markdown preview never stalls.
pub fn warm_up() {
    let _ = highlight_worker().send(HighlightReq::WarmUp);
}

/// Truncate to at most `MOST` characters on a clean UTF-8 boundary
fn trim_source(text: &str) -> &str {
    text.char_indices().nth(MOST).map_or(text, |(at, _)| &text[..at])
}

// ---- Viewport-budgeted, scroll-driven preview stream

type OnMatch = Box<dyn FnOnce(gtk4::Widget)>;

struct StreamState {
    container: glib::WeakRef<gtk4::Box>,
    renderer: Rc<Renderer>,
    chunks: Vec<Chunk>,
    cursor: usize,
    turn: Rc<Cell<u64>>,
    expected_turn: u64,
    /// Becomes `true` on Frame #1 UPDATE so Frame #1 commits cleanly before any incremental append runs
    committed: bool,
    /// `true` while a frame-clock tick callback is currently registered on `scroll`
    tick_active: bool,
    /// `true` once the user has scrolled down (widens ahead-of-viewport buffer from 0.8× to 1.5×)
    user_scrolled: bool,
    /// Pending deep `find` seek: target chunk index, captured matched widget, and post-match buffer height left
    seek_find: Option<usize>,
    seek_matched: Option<gtk4::Widget>,
    seek_buffer_remaining: f64,
    on_match: Option<OnMatch>,
}

/// Handle to an active viewport-budgeted Markdown preview stream owned by `Pane`.
pub struct Stream {
    state: Rc<RefCell<StreamState>>,
}

fn desired_upper(at: &gtk4::Adjustment, user_scrolled: bool) -> f64 {
    let page = at.page_size().max(DEFAULT_VIEWPORT_H);
    let ahead = if user_scrolled || at.value() > 1.0 {
        SCROLL_AHEAD_VIEWPORTS
    } else {
        TOPUP_VIEWPORTS - 1.0
    };
    at.value() + page + page * ahead
}

impl Stream {
    /// Whether unrendered chunks remain below the currently rendered content.
    pub fn has_more(&self) -> bool {
        let s = self.state.borrow();
        s.cursor < s.chunks.len()
    }

    /// Notify the stream of a scroll change (`value-changed` or `changed`) so it tops up on demand.
    pub fn on_scroll(&self, scroll: &gtk4::ScrolledWindow, user_scrolled: bool) {
        let need_tick = {
            let mut s = self.state.borrow_mut();
            if user_scrolled {
                s.user_scrolled = true;
            }
            if s.cursor >= s.chunks.len() || s.turn.get() != s.expected_turn || s.tick_active {
                return;
            }
            if !s.committed && !user_scrolled {
                return;
            }
            let at = scroll.vadjustment();
            at.upper() < desired_upper(&at, s.user_scrolled)
        };
        if need_tick {
            Self::schedule_tick(&self.state, scroll);
        }
    }

    fn schedule_tick(state: &Rc<RefCell<StreamState>>, scroll: &gtk4::ScrolledWindow) {
        {
            let mut s = state.borrow_mut();
            if s.tick_active || s.cursor >= s.chunks.len() || s.turn.get() != s.expected_turn {
                return;
            }
            s.tick_active = true;
        }
        let state_rc = Rc::clone(state);
        scroll.add_tick_callback(move |scroll, _| {
            let mut fire_match: Option<(OnMatch, gtk4::Widget)> = None;
            let keep_going = {
                let mut s = state_rc.borrow_mut();
                if s.turn.get() != s.expected_turn || s.cursor >= s.chunks.len() {
                    s.tick_active = false;
                    return glib::ControlFlow::Break;
                }
                let Some(container) = s.container.upgrade() else {
                    s.tick_active = false;
                    return glib::ControlFlow::Break;
                };
                // Skip once on Frame #1 UPDATE so Frame #1 layouts and paints untouched
                if !s.committed {
                    s.committed = true;
                    return glib::ControlFlow::Continue;
                }
                let at = scroll.vadjustment();
                let start = Instant::now();
                let budget = Duration::from_millis(FRAME_TICK_BUDGET_MS);

                if let Some(target_idx) = s.seek_find {
                    // Frame-budgeted streaming up to `target_idx` + ~1 viewport buffer below it
                    let mut appended = 0usize;
                    while s.cursor < s.chunks.len()
                        && appended < SEEK_MAX_CHUNKS_PER_FRAME
                        && (appended == 0 || start.elapsed() < budget)
                    {
                        let idx = s.cursor;
                        let est_h = s.chunks[idx].est_height();
                        let want_match = idx == target_idx;
                        let matched = s.renderer.render_chunk(&container, &s.chunks[idx], want_match);
                        s.cursor += 1;
                        appended += 1;
                        if want_match {
                            s.seek_matched = matched;
                        } else if s.seek_matched.is_some() {
                            s.seek_buffer_remaining -= est_h;
                        }
                        if s.seek_matched.is_some() && s.seek_buffer_remaining <= 0.0 {
                            break;
                        }
                    }
                    let seek_done = (s.seek_matched.is_some() && s.seek_buffer_remaining <= 0.0)
                        || s.cursor >= s.chunks.len();
                    if seek_done {
                        s.seek_find = None;
                        if let (Some(cb), Some(widget)) = (s.on_match.take(), s.seek_matched.take()) {
                            fire_match = Some((cb, widget));
                        }
                        false
                    } else {
                        true
                    }
                } else {
                    if at.value() > 1.0 {
                        s.user_scrolled = true;
                    }
                    let target_upper = desired_upper(&at, s.user_scrolled);
                    let shortfall = target_upper - at.upper();
                    if shortfall <= 0.0 {
                        false
                    } else {
                        let step_target = shortfall.min(STEP_TARGET_HEIGHT);
                        let mut added_h = 0.0;
                        let mut added_cost = 0usize;
                        let mut appended = 0usize;
                        while s.cursor < s.chunks.len()
                            && (appended == 0
                                || (added_h < step_target
                                    && added_cost < STEP_MAX_COST
                                    && start.elapsed() < budget))
                        {
                            let idx = s.cursor;
                            added_h += s.chunks[idx].est_height();
                            added_cost += s.chunks[idx].widget_cost();
                            s.renderer.render_chunk(&container, &s.chunks[idx], false);
                            s.cursor += 1;
                            appended += 1;
                        }
                        s.cursor < s.chunks.len() && (at.upper() + added_h) < target_upper
                    }
                }
            };
            if let Some((cb, widget)) = fire_match {
                cb(widget);
            }
            if keep_going {
                glib::ControlFlow::Continue
            } else {
                state_rc.borrow_mut().tick_active = false;
                glib::ControlFlow::Break
            }
        });
    }
}

/// Render Markdown into `container` with a strict Frame #1 viewport budget (~1.3× viewport),
/// zero main-thread `syntect` work, chunked large lists/tables, and scroll-driven on-demand
/// streaming for the remainder. If a `find` match lies deep in the document, streams smoothly
/// on frame ticks (≤ 5 ms/frame) until reached and invokes `on_match`.
#[allow(clippy::too_many_arguments)]
pub fn render_incremental(
    container: &gtk4::Box,
    scroll: &gtk4::ScrolledWindow,
    source: &str,
    opts: Options,
    images: &Images,
    turn: Rc<Cell<u64>>,
    expected_turn: u64,
    on_match: impl FnOnce(gtk4::Widget) + 'static,
) -> (Option<gtk4::Widget>, Option<Stream>) {
    let trimmed = trim_source(source);
    let epoch = PANE_EPOCH.fetch_add(1, Ordering::Relaxed) + 1;
    let doc = parse_with(trimmed, ParseOptions::notes().with_highlighting(false));
    let renderer = Rc::new(Renderer::new(
        &opts,
        images,
        trimmed,
        Some((turn.clone(), expected_turn)),
        Some(epoch),
    ));
    let (chunks, found_chunk_idx) = flatten_blocks(
        doc.blocks,
        renderer.metrics,
        opts.width,
        opts.wide,
        &opts.find,
        &opts.images,
    );

    let viewport_h = {
        let ps = scroll.vadjustment().page_size();
        if ps > 100.0 { ps } else { DEFAULT_VIEWPORT_H }
    };
    let target_h = (viewport_h * FIRST_VIEWPORTS).clamp(750.0, 950.0);

    let mut cursor = 0usize;
    let mut rendered_h = 0.0;
    let mut rendered_cost = 0usize;
    let mut matched_widget = None;
    let sync_find_target = found_chunk_idx.filter(|&idx| idx < SYNC_FIND_MAX_CHUNKS);

    while cursor < chunks.len() {
        let need_for_near_find = sync_find_target.is_some_and(|f| cursor <= f) && rendered_cost < SYNC_FIND_MAX_COST;
        if cursor > 0 && !need_for_near_find && (rendered_h >= target_h || rendered_cost >= FIRST_MAX_COST) {
            break;
        }
        let want_match = found_chunk_idx == Some(cursor);
        let est_h = chunks[cursor].est_height();
        let cost = chunks[cursor].widget_cost();
        if let Some(w) = renderer.render_chunk(container, &chunks[cursor], want_match) && want_match {
            matched_widget = Some(w);
        }
        rendered_h += est_h;
        rendered_cost += cost;
        cursor += 1;
    }

    if cursor >= chunks.len() {
        return (matched_widget, None);
    }

    let seek_find = found_chunk_idx.filter(|&idx| idx >= cursor);
    let state = Rc::new(RefCell::new(StreamState {
        container: container.downgrade(),
        renderer,
        chunks,
        cursor,
        turn,
        expected_turn,
        committed: false,
        tick_active: false,
        user_scrolled: false,
        seek_find,
        seek_matched: None,
        seek_buffer_remaining: viewport_h,
        on_match: seek_find.map(|_| Box::new(on_match) as OnMatch),
    }));
    Stream::schedule_tick(&state, scroll);
    (matched_widget, Some(Stream { state }))
}

/// Render Markdown synchronously into `container` (used by `Body` which needs exact height immediately).
/// Code blocks still highlight off-thread and swap Pango attributes in place without altering height.
pub fn render_sync(container: &gtk4::Box, source: &str, opts: &Options, images: &Images) {
    let trimmed = trim_source(source);
    let doc = parse_with(trimmed, ParseOptions::notes().with_highlighting(false));
    let renderer = Renderer::new(opts, images, trimmed, None, None);
    for block in &doc.blocks {
        if let Some(w) = renderer.render_block(block, true, false, 0) {
            container.append(&w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_detection_en_and_de() {
        assert_eq!(detect_lang("The ferry timetable had been printed in 1987 and was still true."), Lang::English);
        assert_eq!(detect_lang("Die Überprüfung der Batterie ergibt eine gute Laufzeit und keine Fehler."), Lang::German);
    }

    #[test]
    fn hyphenation_inserts_soft_hyphens_only_on_long_words() {
        let mut out = String::new();
        hyphenate_piece("The cartographer works", Lang::English, &mut out);
        assert!(out.contains('\u{00AD}'), "{out:?}");
        assert_eq!(out.replace('\u{00AD}', ""), "The cartographer works");
        let mut de = String::new();
        hyphenate_piece("Die Energieversorgung läuft", Lang::German, &mut de);
        assert!(de.contains('\u{00AD}'), "{de:?}");
        assert_eq!(de.replace('\u{00AD}', ""), "Die Energieversorgung läuft");
        let mut short = String::new();
        hyphenate_piece("a cat dog", Lang::English, &mut short);
        assert!(!short.contains('\u{00AD}'));
    }

    #[test]
    fn image_allowlist_blocks_unlisted_and_remote_paths() {
        let opts = Options {
            width: 600,
            wide: false,
            find: vec![],
            images: BTreeMap::from([("note/pic.png".into(), PathBuf::from("/vault/note/pic.png"))]),
        };
        let r = Renderer::new(&opts, &Images::default(), "", None, None);
        assert_eq!(r.resolve_image(Some("note/pic.png")), Some(Path::new("/vault/note/pic.png")));
        assert_eq!(r.resolve_image(Some("./note/pic.png")), Some(Path::new("/vault/note/pic.png")));
        assert_eq!(r.resolve_image(Some("https://example.org/pic.png")), None);
        assert_eq!(r.resolve_image(Some("/etc/passwd")), None);
        assert_eq!(r.resolve_image(Some("../outside.png")), None);
    }

    #[test]
    fn flatten_splits_large_list_preserving_numbering() {
        let md: String = (1..=120).map(|i| format!("{i}. List item number {i}\n")).collect();
        let doc = parse_with(&md, ParseOptions::notes().with_highlighting(false));
        assert_eq!(doc.blocks.len(), 1);
        let (chunks, found) = flatten_blocks(doc.blocks, Metrics::for_width(false), 620, false, &["number 95".into()], &BTreeMap::new());
        assert_eq!(chunks.len(), 120 / LIST_CHUNK_ITEMS);
        assert_eq!(found, Some(94 / LIST_CHUNK_ITEMS));
        for (idx, chunk) in chunks.iter().enumerate() {
            match chunk {
                Chunk::ListSlice { start, items, .. } => {
                    assert_eq!(*start, Some(1 + (idx * LIST_CHUNK_ITEMS) as u64));
                    assert_eq!(items.len(), LIST_CHUNK_ITEMS);
                }
                _ => panic!("expected ListSlice"),
            }
        }
    }

    #[test]
    fn flatten_splits_large_table_preserving_offsets() {
        let mut md = String::from("| A | B | C | D | E |\n|:--|:--|:--|:--|:--|\n");
        for i in 1..=50 {
            md.push_str(&format!("| r{i}c1 | r{i}c2 | r{i}c3 | r{i}c4 | r{i}c5 |\n"));
        }
        let doc = parse_with(&md, ParseOptions::notes().with_highlighting(false));
        assert_eq!(doc.blocks.len(), 1);
        let (chunks, found) = flatten_blocks(doc.blocks, Metrics::for_width(false), 620, false, &["r42c3".into()], &BTreeMap::new());
        assert!(chunks.len() >= 5, "expected chunked table, got {}", chunks.len());
        assert!(found.is_some());
        let mut seen = 0usize;
        for (idx, chunk) in chunks.iter().enumerate() {
            match chunk {
                Chunk::TableStart { rows, total_rows, .. } => {
                    assert_eq!(idx, 0);
                    assert_eq!(*total_rows, 50);
                    seen += rows.len();
                }
                Chunk::TableRows { row_offset, rows, total_rows, .. } => {
                    assert_eq!(*total_rows, 50);
                    assert_eq!(*row_offset, seen);
                    seen += rows.len();
                }
                _ => panic!("expected table chunks"),
            }
        }
        assert_eq!(seen, 50);
    }

    #[test]
    fn fit_image_size_respects_room_and_max_height() {
        assert_eq!(fit_image_size(620, 256, 160), (256, 160));
        assert_eq!(fit_image_size(620, 1200, 600), (556, 278));
        assert_eq!(fit_image_size(620, 400, 800), (140, 280));
    }
}
