//! Shared editorial Markdown renderer for GTK4/Pango/GSK, backed by `markdown-reformed`.
//!
//! Matches the typography, spacing, code palette, and math rendering of Hey Computer's
//! editorial stylesheet (`viewer.css`, `code.json`, `Euler-Math.otf`) directly on the
//! launcher's Material 3 surface with zero WebKit overhead.
use crate::{cell::Images, pane::{color, is_dark, place}};
use gtk4::{gdk, gdk_pixbuf, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};
use hypher::{Lang, hyphenate};
use markdown_reformed::{
    Alignment, Block, CalloutKind, Inline, ListItem, MathItem, MathLayout, ParseOptions,
    PathOp, colors as code_colors, glyph_outline, layout_math, parse_with,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
};

/// Maximum characters rendered in a single view
const MOST: usize = 20_000;
/// Maximum height of an embedded local image
const MAX_IMAGE_HEIGHT: f64 = 280.0;
/// Blocks rendered immediately before dripping the rest on idle
pub const FIRST_BLOCKS: usize = 14;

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
        self.finish_with(classes, justify, align, xalign, true, 1)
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

// ---- Block renderer

struct Renderer {
    metrics: Metrics,
    width: i32,
    find: Vec<String>,
    images_map: BTreeMap<String, PathBuf>,
    images: Images,
    lang: Lang,
    dark: bool,
}

impl Renderer {
    fn new(opts: &Options, images: &Images, source: &str) -> Self {
        Self {
            metrics: Metrics::for_width(opts.wide),
            width: opts.width,
            find: opts.find.clone(),
            images_map: opts.images.clone(),
            images: images.clone(),
            lang: detect_lang(source),
            dark: is_dark(),
        }
    }

    fn resolve_image(&self, url: Option<&str>) -> Option<&Path> {
        let key = url?;
        if let Some(p) = self.images_map.get(key) { return Some(p.as_path()) }
        let trimmed = key.trim_start_matches("./");
        if let Some(p) = self.images_map.get(trimmed) { return Some(p.as_path()) }
        let decoded = trimmed.replace("%20", " ");
        self.images_map.get(&decoded).map(PathBuf::as_path)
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
            Block::Code { raw, lines, .. } => Some(self.render_code(raw, lines)),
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
        if let Some(path) = self.resolve_image(url) && let Some((_, w, h)) = gdk_pixbuf::Pixbuf::file_info(path) {
            let room = f64::from((self.width - 64).max(120));
            let scale = (room / f64::from(w)).min(MAX_IMAGE_HEIGHT / f64::from(h)).min(1.0);
            let size = (((f64::from(w) * scale) as i32).max(1), ((f64::from(h) * scale) as i32).max(1));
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
        // Unlisted or remote image: render disarmed chip matching viewer.css `.disarmed-image`
        let chip = gtk4::Box::builder().css_classes(["md-disarmed-image"]).spacing(6).halign(gtk4::Align::Start).build();
        chip.append(&gtk4::Label::builder().label("󰋩").css_classes(["md-disarmed-icon"]).build());
        let label = if alt.trim().is_empty() { "Image" } else { alt.trim() };
        chip.append(&gtk4::Label::builder().label(label).ellipsize(pango::EllipsizeMode::End).max_width_chars(48).build());
        chip.upcast()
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
                .halign(gtk4::Align::Center)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .build();
            card.append(&fallback);
        }
        card.upcast()
    }

    fn render_code(&self, raw: &str, lines: &[Vec<markdown_reformed::highlight::TokenRun>]) -> gtk4::Widget {
        let line_count = lines.len().max(1);
        let gutter_text: String = (1..=line_count).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        let gutter = gtk4::Label::builder()
            .label(&gutter_text)
            .css_classes(["md-code-gutter"])
            .xalign(1.0)
            .yalign(0.0)
            .valign(gtk4::Align::Start)
            .build();

        let mut code_text = String::new();
        let attrs = pango::AttrList::new();
        let (fr, fg, fb) = role_rgb("on-tertiary-container");
        let (br, bg, bb) = role_rgb("tertiary-container");

        for (idx, line) in lines.iter().enumerate() {
            if idx > 0 { code_text.push('\n') }
            for run in line {
                let start = code_text.len();
                code_text.push_str(&run.text);
                let end = code_text.len();
                let look = code_colors::look(run.token);
                let (r, g, b) = parse_hex(look.color(self.dark));
                insert_attr(&attrs, pango::AttrColor::new_foreground(r, g, b).into(), start, end);
                if look.bold { insert_attr(&attrs, pango::AttrInt::new_weight(pango::Weight::Bold).into(), start, end) }
                if look.italic { insert_attr(&attrs, pango::AttrInt::new_style(pango::Style::Italic).into(), start, end) }
            }
        }
        if lines.is_empty() && !raw.is_empty() {
            code_text.push_str(raw.trim_end_matches('\n'));
        }
        // Highlight `find` hits inside code blocks
        if !self.find.is_empty() {
            let mut offset = 0usize;
            while offset < code_text.len() {
                let Some((at, end)) = place(&code_text[offset..], &self.find) else { break };
                let (s, e) = (offset + at, offset + end);
                insert_attr(&attrs, pango::AttrColor::new_foreground(fr, fg, fb).into(), s, e);
                insert_attr(&attrs, pango::AttrColor::new_background(br, bg, bb).into(), s, e);
                insert_attr(&attrs, pango::AttrInt::new_weight(pango::Weight::Bold).into(), s, e);
                offset = e;
            }
        }

        let code = gtk4::Label::builder().css_classes(["md-code-text"]).xalign(0.0).yalign(0.0).selectable(false).build();
        code.set_text(&code_text);
        code.set_attributes(Some(&attrs));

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
            glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                if let Some(b) = weak.upgrade() { b.set_label("Copy") }
            });
        });

        let overlay = gtk4::Overlay::builder().css_classes(["md-code-block"]).child(&body).overflow(gtk4::Overflow::Hidden).build();
        overlay.add_overlay(&copy);
        overlay.upcast()
    }

    fn render_list(&self, start: Option<u64>, tight: bool, items: &[ListItem], depth: usize) -> gtk4::Widget {
        let classes: &[&str] = if depth == 0 {
            if tight { &["md-list", "md-list-tight"] } else { &["md-list"] }
        } else {
            &["md-list", "md-list-nested"]
        };
        let list = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).css_classes(classes).build();
        for (idx, item) in items.iter().enumerate() {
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
            list.append(&row);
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

    fn render_table(&self, alignments: &[Alignment], header: &[Vec<Inline>], rows: &[Vec<Vec<Inline>>]) -> gtk4::Widget {
        let grid = gtk4::Grid::builder().css_classes(["md-table"]).hexpand(true).build();
        let cell_align = |col: usize| match alignments.get(col).copied().unwrap_or(Alignment::None) {
            Alignment::Center => (gtk4::Justification::Center, 0.5f32),
            Alignment::Right => (gtk4::Justification::Right, 1.0f32),
            _ => (gtk4::Justification::Left, 0.0f32),
        };
        for (x, cell) in header.iter().enumerate() {
            let (just, xa) = cell_align(x);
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
        let last_row = rows.len().saturating_sub(1);
        for (y, row) in rows.iter().enumerate() {
            let classes: &[&str] = if y == last_row { &["md-td", "md-td-last"] } else { &["md-td"] };
            for (x, cell) in row.iter().enumerate() {
                let (just, xa) = cell_align(x);
                let mut b = InlineBuilder::new(&self.find, None, self.metrics.table_cell(), self.metrics.code(), self.dark);
                b.push_inlines(cell, InlineStyle::default());
                let w = b.finish_with(classes, false, just, xa, true, 36);
                w.set_valign(gtk4::Align::Fill);
                grid.attach(&w, x as i32, (y + 1) as i32, 1, 1);
            }
        }
        let scroll = gtk4::ScrolledWindow::builder()
            .child(&grid)
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .focusable(false)
            .build();
        let frame = gtk4::Box::builder().css_classes(["md-table-scroll"]).overflow(gtk4::Overflow::Hidden).build();
        frame.append(&scroll);
        frame.upcast()
    }
}

fn is_whitespace_only(inlines: &[Inline]) -> bool {
    inlines.iter().all(|i| match i {
        Inline::Text { text } => text.trim().is_empty(),
        Inline::SoftBreak | Inline::HardBreak => true,
        _ => false,
    })
}

/// Pre-warms the syntax highlighter on a background thread so opening a Markdown preview never stalls.
pub fn warm_up() {
    std::thread::spawn(markdown_reformed::highlight::warm_up);
}

/// Truncate to at most `MOST` characters on a clean UTF-8 boundary
fn trim_source(text: &str) -> &str {
    text.char_indices().nth(MOST).map_or(text, |(at, _)| &text[..at])
}

/// Render Markdown into `container`, rendering the first blocks synchronously (up to the first
/// `find` match plus `FIRST_BLOCKS`) and dripping the remainder on low-priority idle ticks while
/// `turn` matches `expected_turn`. Returns the widget of the first block matching `find`.
pub fn render_incremental(
    container: &gtk4::Box,
    source: &str,
    opts: Options,
    images: &Images,
    turn: Rc<Cell<u64>>,
    expected_turn: u64,
) -> Option<gtk4::Widget> {
    let trimmed = trim_source(source);
    let doc = parse_with(trimmed, ParseOptions::notes());
    let renderer = Rc::new(Renderer::new(&opts, images, trimmed));
    let found_idx = if opts.find.is_empty() {
        None
    } else {
        doc.blocks.iter().position(|block| {
            let mut plain = String::new();
            block_plain(block, &mut plain);
            place(&plain, &opts.find).is_some()
        })
    };
    let immediate = found_idx.map_or(FIRST_BLOCKS, |idx| idx + FIRST_BLOCKS);
    let mut iter = doc.blocks.into_iter();
    let mut matched_widget = None;
    for n in 0..immediate {
        let Some(block) = iter.next() else { break };
        if let Some(w) = renderer.render_block(&block, true, false, 0) {
            if Some(n) == found_idx { matched_widget = Some(w.clone()) }
            container.append(&w);
        }
    }
    let rest: Vec<Block> = iter.collect();
    if !rest.is_empty() {
        let rest = Rc::new(RefCell::new(rest.into_iter()));
        let weak_box = container.downgrade();
        glib::idle_add_local_full(glib::Priority::LOW, move || {
            if turn.get() != expected_turn { return glib::ControlFlow::Break }
            let Some(box_) = weak_box.upgrade() else { return glib::ControlFlow::Break };
            let mut iter = rest.borrow_mut();
            for _ in 0..3 {
                let Some(block) = iter.next() else { return glib::ControlFlow::Break };
                if let Some(w) = renderer.render_block(&block, true, false, 0) { box_.append(&w) }
            }
            if iter.as_slice().is_empty() { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        });
    }
    matched_widget
}

/// Render Markdown synchronously into `container` (used by `Body` which needs exact height immediately).
pub fn render_sync(container: &gtk4::Box, source: &str, opts: &Options, images: &Images) {
    let trimmed = trim_source(source);
    let doc = parse_with(trimmed, ParseOptions::notes());
    let renderer = Renderer::new(opts, images, trimmed);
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
        let r = Renderer::new(&opts, &Images::default(), "");
        assert_eq!(r.resolve_image(Some("note/pic.png")), Some(Path::new("/vault/note/pic.png")));
        assert_eq!(r.resolve_image(Some("./note/pic.png")), Some(Path::new("/vault/note/pic.png")));
        assert_eq!(r.resolve_image(Some("https://example.org/pic.png")), None);
        assert_eq!(r.resolve_image(Some("/etc/passwd")), None);
        assert_eq!(r.resolve_image(Some("../outside.png")), None);
    }
}
