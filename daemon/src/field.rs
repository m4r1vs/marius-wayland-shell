//! The two pieces of a menu: the field that one types in, and the panel below it. The picker is made of them too.
use crate::{blob::{Blob, Shape}, spring::animated, theme::{SCOPE, SURFACE, glyph}};
use gtk4::{Align, Orientation, Widget, pango::EllipsizeMode, prelude::*};
use protocol::Icon;

/// How wide both are, if there is room on the monitor
pub const WIDTH: i32 = 760;
/// Between the field and the panel, and between the edge of a panel and what is in it
pub const PAD: i32 = 12;
/// How high a field is at least
pub const HEIGHT: i32 = 88;
/// The same with a hint in it
pub const HEIGHT_HINT: i32 = 104;
/// The shape behind the icon. It turns with [`Blob::set_shape`]
pub const COOKIE: Shape = Shape { lobes: 9, size: 64.0, depth: 0.06, turn: 0.0 };

/// An icon on a cookie, what one types with a hint below it, and a word at the end
pub struct Field {
    /// The field itself. Its colors are those of its accent, see [`set_accent`](crate::theme::set_accent)
    pub root: gtk4::Box,
    /// Behind the icon
    pub cookie: Blob,
    /// At the end. `confirm` as a class of it is a question, and `danger` with it one about something that cannot be undone
    pub status: gtk4::Label,
    icon: gtk4::Overlay,
    sign: gtk4::Label,
    portrait: gtk4::Image,
    hint: gtk4::Label,
}

impl Field {
    /// Around `input`, which is a [`gtk4::Text`] in the shell. The field becomes higher with it
    pub fn new(input: &impl IsA<Widget>) -> Self {
        let cookie = Blob::new(COOKIE);
        cookie.set_size_request(64, 64);
        let icon = gtk4::Overlay::builder().child(&cookie).valign(Align::Center).build();
        let sign = gtk4::Label::new(None);
        icon.add_overlay(&sign);
        let portrait = gtk4::Image::builder().visible(false).build();
        icon.add_overlay(&portrait);
        icon.set_measure_overlay(&portrait, true);
        // Labels fill the width that there is. With `max_width_chars` a long text does not ask for more, or the window would become wider
        let hint = gtk4::Label::builder().css_classes(["about-text"]).xalign(0.0).max_width_chars(1).ellipsize(EllipsizeMode::End).visible(false).build();
        let texts = gtk4::Box::builder().orientation(Orientation::Vertical).valign(Align::Center).hexpand(true).build();
        texts.append(input);
        texts.append(&hint);
        let status = gtk4::Label::builder().css_classes(["status"]).valign(Align::Center).max_width_chars(32).ellipsize(EllipsizeMode::End).build();
        let root = gtk4::Box::builder().css_classes(["search", SCOPE]).spacing(20).height_request(HEIGHT).overflow(gtk4::Overflow::Hidden).build();
        for w in [icon.upcast_ref::<Widget>(), texts.upcast_ref(), status.upcast_ref()] { root.append(w) }
        if !animated() { root.add_css_class("still") }
        Self { root, cookie, status, icon, sign, portrait, hint }
    }

    /// A line below the input. The field is higher with it
    pub fn set_hint(&self, hint: Option<&str>) {
        let hint = hint.filter(|t| !t.is_empty());
        self.hint.set_visible(hint.is_some());
        self.hint.set_text(hint.unwrap_or_default());
        self.root.set_height_request(self.height());
    }

    /// How high it is, if the input has one line
    pub fn height(&self) -> i32 { if self.hint.get_visible() { HEIGHT_HINT } else { HEIGHT } }

    /// A magnifying glass if there is none. A picture is there without a shape around it, only while it is `busy` that turns behind it
    pub fn set_icon(&self, icon: Option<&Icon>, busy: bool) {
        let picture = icon.filter(|i| i.path.is_some() || i.app.is_some());
        self.sign.set_text(if picture.is_some() { "" } else { icon.and_then(|i| i.name.as_deref().map(glyph).or(i.text.as_deref())).unwrap_or("󰍉") });
        self.cookie.set_opacity(if picture.is_none() || busy { 1.0 } else { 0.0 });
        self.portrait.set_visible(picture.is_some());
        let Some(icon) = picture else { return self.icon.set_size_request(-1, -1) };
        let size = if icon.path.is_some() { self.height() - 16 } else { 56 };
        // As much room as without the cookie, so the text next to it stays where it is
        self.icon.set_size_request(size.max(64), -1);
        self.portrait.set_pixel_size(if busy { 48 } else { size });
        // Not again for each key that is typed
        let name = icon.path.as_ref().map_or_else(|| icon.app.clone().unwrap_or_default(), |p| p.to_string_lossy().into_owned());
        if self.portrait.widget_name() == name { return }
        self.portrait.set_widget_name(&name);
        match &icon.path { Some(path) => self.portrait.set_from_file(Some(path)), None => self.portrait.set_icon_name(Some(&name)) }
    }
}

/// The panel below a field. What is in it keeps its own style, see [`SURFACE`]
pub fn panel() -> gtk4::Box {
    let panel = gtk4::Box::builder().css_classes(["panel", SURFACE]).orientation(Orientation::Vertical).build();
    if !animated() { panel.add_css_class("still") }
    panel
}
