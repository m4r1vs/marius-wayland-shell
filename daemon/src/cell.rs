//! The widgets of one row. They are used again for other rows.
use crate::{blob::{Blob, Shape}, spring::*, stage::Rect};
use gtk4::{gdk, gdk_pixbuf, gio, glib, graphene, prelude::*};
use protocol::{Icon, Row, State};
use std::{cell::RefCell, collections::HashMap, path::PathBuf, sync::LazyLock};

pub fn glyph(name: &str) -> &'static str {
    static GLYPHS: LazyLock<HashMap<String, String>> = LazyLock::new(|| serde_json::from_str(include_str!("icons.json")).expect("icons"));
    GLYPHS.get(name).map_or("󰋖", String::as_str)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind { Row, Tile, Grid }

pub struct Cell {
    pub root: gtk4::Box,
    pub kind: Kind,
    pub at: Rect,
    /// How far it still is from there
    pub off: [Spring; 2],
    pub version: u64,
    sign: gtk4::Label,
    /// What only a row or tile has. A grid has many cells, so they are nothing but the sign
    more: Option<More>,
}

struct More {
    blob: Blob,
    icon: gtk4::Image,
    mark: gtk4::Overlay,
    title: gtk4::Label,
    subtitle: gtk4::Label,
    hint: gtk4::Label,
    picture: gtk4::Picture,
}

fn label(class: &str, parent: &gtk4::Box) -> gtk4::Label {
    let label = gtk4::Label::builder().css_classes([class]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build();
    parent.append(&label);
    label
}

impl Cell {
    pub fn new(kind: Kind) -> Self {
        let tile = kind == Kind::Tile;
        let root = gtk4::Box::builder().css_classes([match kind { Kind::Row => "row", Kind::Tile => "tile", Kind::Grid => "cell" }]).build();
        root.set_orientation(if tile { gtk4::Orientation::Vertical } else { gtk4::Orientation::Horizontal });
        let sign = gtk4::Label::builder().css_classes(["sign"]).build();
        let still = Spring::new(0.0, motion().default);
        if kind == Kind::Grid {
            sign.set_hexpand(true);
            root.append(&sign);
            return Self { root, kind, at: Rect::default(), off: [still; 2], version: u64::MAX, sign, more: None };
        }
        let blob = Blob::new(Self::shape(kind, false));
        let icon = gtk4::Image::builder().pixel_size(32).build();
        let mark = gtk4::Overlay::builder().child(&blob).css_classes(["mark"]).valign(gtk4::Align::Center).halign(gtk4::Align::Center).build();
        mark.add_overlay(&icon);
        mark.add_overlay(&sign);
        root.append(&mark);
        let texts = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).valign(gtk4::Align::Center).hexpand(true).build();
        root.append(&texts);
        let (title, subtitle) = (label("title", &texts), label("subtitle", &texts));
        let picture = gtk4::Picture::builder().css_classes(["picture"]).content_fit(gtk4::ContentFit::Contain).can_shrink(true).halign(gtk4::Align::Start).build();
        texts.prepend(&picture);
        let hint = label("hint", if tile { &texts } else { &root });
        if tile {
            for l in [&title, &subtitle, &hint] { l.set_halign(gtk4::Align::Center) }
            root.set_valign(gtk4::Align::Fill);
        }
        Self { root, kind, at: Rect::default(), off: [still; 2], version: u64::MAX, sign, more: Some(More { blob, icon, mark, title, subtitle, hint, picture }) }
    }

    fn shape(kind: Kind, on: bool) -> Shape {
        let size = if kind == Kind::Tile { 72.0 } else { 52.0 };
        if on { Shape { lobes: 7, size: size + 4.0, depth: 0.07, turn: 0.0 } } else { Shape { lobes: 7, size, depth: 0.0, turn: -0.2 } }
    }

    pub fn select(&self, on: bool, animate: bool) {
        if on { self.root.add_css_class("selected") } else { self.root.remove_css_class("selected") }
        if let Some(more) = &self.more { more.blob.set_shape(Self::shape(self.kind, on), animate) }
    }

    pub fn bind(&self, row: &Row, lines: u8, below: bool, marked: bool, images: &Images) {
        let text = |label: &gtk4::Label, text: Option<&str>| { label.set_visible(text.is_some_and(|t| !t.is_empty())); label.set_text(text.unwrap_or_default()) };
        for (class, on) in [("active", row.state.contains(&State::Active)), ("urgent", row.state.contains(&State::Urgent)), ("disabled", row.state.contains(&State::Disabled)), ("marked", marked)] {
            if on { self.root.add_css_class(class) } else { self.root.remove_css_class(class) }
        }
        let none = Icon::default();
        let icon = row.icon.as_ref().unwrap_or(&none);
        text(&self.sign, icon.name.as_deref().map(glyph).or(icon.text.as_deref()));
        let Some(more) = &self.more else { return };
        let several = lines > 1;
        more.title.set_wrap(several);
        more.title.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        more.title.set_lines(if several { lines.into() } else { -1 });
        more.title.set_single_line_mode(!several);
        if several { more.title.add_css_class("long") } else { more.title.remove_css_class("long") }
        text(&more.title, Some(&row.title));
        let below = below && self.kind == Kind::Row;
        text(&more.subtitle, if below { row.hint.as_deref().or(row.subtitle.as_deref()) } else { row.subtitle.as_deref() });
        text(&more.hint, row.hint.as_deref().filter(|_| !below));
        more.mark.set_visible(row.icon.is_some());
        let side = if self.kind == Kind::Tile { 84 } else { 60 };
        more.blob.set_size_request(side, side);
        more.blob.set_fill(icon.color.as_deref().filter(|c| c.starts_with('#')).and_then(|c| gdk::RGBA::parse(c).ok()));
        more.icon.set_visible(icon.app.is_some() || icon.path.is_some());
        if let Some(app) = &icon.app { match gio::Icon::for_string(app) { Ok(i) => more.icon.set_from_gicon(&i), Err(_) => more.icon.set_icon_name(Some("application-x-executable")) } }
        if let Some(path) = &icon.path { more.icon.set_from_file(Some(path)) }
        more.picture.set_visible(row.image.is_some());
        more.picture.set_height_request(if row.image.is_some() { IMAGE } else { -1 });
        match &row.image { Some(path) => images.show(path, &more.picture), None => more.picture.set_paintable(gdk::Paintable::NONE) }
    }
}

/// Out of the window with it, so the widgets go too
impl Drop for Cell { fn drop(&mut self) { self.root.unparent() } }

pub const IMAGE: i32 = 168;

type Waiting = Vec<glib::WeakRef<gtk4::Picture>>;
enum Loaded { Waiting(Waiting), Ready(Option<gdk::Paintable>) }

/// Scaled down in threads. Only for as long as the window is open
#[derive(Default, Clone)]
pub struct Images(std::rc::Rc<RefCell<HashMap<PathBuf, Loaded>>>);

impl Images {
    pub fn clear(&self) { self.0.borrow_mut().clear() }
    fn show(&self, path: &PathBuf, to: &gtk4::Picture) {
        to.set_widget_name(&path.to_string_lossy());
        match self.0.borrow_mut().get_mut(path) {
            Some(Loaded::Ready(texture)) => return to.set_paintable(texture.as_ref()),
            Some(Loaded::Waiting(all)) => { to.set_paintable(gdk::Paintable::NONE); return all.push(to.downgrade()) }
            None => to.set_paintable(gdk::Paintable::NONE),
        }
        self.0.borrow_mut().insert(path.clone(), Loaded::Waiting(vec![to.downgrade()]));
        let (this, path) = (self.clone(), path.clone());
        glib::spawn_future_local(async move {
            let file = path.clone();
            let side = IMAGE * 2;
            // The texture is made from plain bytes, a Pixbuf cannot leave its thread
            let data = gio::spawn_blocking(move || {
                let p = gdk_pixbuf::Pixbuf::from_file_at_scale(file, side * 2, side, true).ok()?;
                Some((p.width(), p.height(), p.has_alpha(), p.rowstride() as usize, p.read_pixel_bytes()))
            }).await.ok().flatten();
            let texture = data.map(|(w, h, alpha, stride, bytes)| {
                let format = if alpha { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
                let texture = gdk::MemoryTexture::new(w, h, format, &bytes, stride);
                // Half the size, for sharp pictures on displays with a scale. The widget would take all of it otherwise
                let (w, h) = (w as f32 / 2.0, h as f32 / 2.0);
                let snapshot = gtk4::Snapshot::new();
                snapshot.append_texture(&texture, &graphene::Rect::new(0.0, 0.0, w, h));
                snapshot.to_paintable(Some(&graphene::Size::new(w, h)))
            }).flatten();
            let Some(entry) = this.0.borrow_mut().insert(path.clone(), Loaded::Ready(texture.clone())) else { this.0.borrow_mut().remove(&path); return };
            if let Loaded::Waiting(all) = entry {
                // One that shows another row by now has another name
                for to in all.iter().filter_map(|w| w.upgrade()).filter(|to| *to.widget_name() == *path.to_string_lossy()) { to.set_paintable(texture.as_ref()) }
            }
        });
    }
}
