//! The frame of a picture among tiles: a leaf, and with a wavy line around it once it is selected. The line has the CSS
//! `color`, so the style sheet decides about it.
use crate::spring::*;
use gtk4::{glib, graphene, gsk, prelude::*, subclass::prelude::*};
use std::{cell::Cell, f64::consts::{FRAC_PI_2, TAU}};

/// The large and the small corners of the leaf
const LEAF: (f64, f64) = (48.0, 16.0);
/// The width of the line, how far its waves go to each side of its middle, how long one is, and the corners of its middle
const LINE: f64 = 6.0;
const WAVE: f64 = 4.5;
const LENGTH: f64 = 45.7;
const ROUND: f64 = 59.0;
/// Points for each wave
const STEPS: usize = 12;

/// `count` points evenly along a rounded rectangle, with the direction to the outside, from the middle of the upper edge.
/// `corners` from the top left, clockwise
fn outline(width: f64, height: f64, inset: f64, corners: [f64; 4], count: usize) -> Vec<[f64; 4]> {
    let (x0, y0, x1, y1) = (inset, inset, width - inset, height - inset);
    let [tl, tr, br, bl] = corners;
    // A line has its start and its direction, an arc its middle, radius and first angle
    enum Part { Line([f64; 4]), Arc([f64; 4]) }
    let middle = width / 2.0;
    let parts = [
        (Part::Line([middle, y0, 1.0, 0.0]), x1 - tr - middle), (Part::Arc([x1 - tr, y0 + tr, tr, -FRAC_PI_2]), tr * FRAC_PI_2),
        (Part::Line([x1, y0 + tr, 0.0, 1.0]), y1 - br - y0 - tr), (Part::Arc([x1 - br, y1 - br, br, 0.0]), br * FRAC_PI_2),
        (Part::Line([x1 - br, y1, -1.0, 0.0]), x1 - br - x0 - bl), (Part::Arc([x0 + bl, y1 - bl, bl, FRAC_PI_2]), bl * FRAC_PI_2),
        (Part::Line([x0, y1 - bl, 0.0, -1.0]), y1 - bl - y0 - tl), (Part::Arc([x0 + tl, y0 + tl, tl, 2.0 * FRAC_PI_2]), tl * FRAC_PI_2),
        (Part::Line([x0 + tl, y0, 1.0, 0.0]), middle - x0 - tl),
    ];
    let all: f64 = parts.iter().map(|(_, length)| length.max(0.0)).sum();
    let (mut part, mut before) = (0, 0.0);
    (0..count).map(|i| {
        let at = i as f64 * all / count as f64;
        while part + 1 < parts.len() && at > before + parts[part].1.max(0.0) { before += parts[part].1.max(0.0); part += 1 }
        let rest = at - before;
        match parts[part].0 {
            Part::Line([x, y, dx, dy]) => [x + dx * rest, y + dy * rest, dy, -dx],
            Part::Arc([x, y, r, from]) => { let (sin, cos) = (from + if r > 0.0 { rest / r } else { 0.0 }).sin_cos(); [x + r * cos, y + r * sin, cos, sin] }
        }
    }).collect()
}

/// The middle of the line. `on` is 0 for the leaf and 1 for all of the waves
fn wavy(width: f64, height: f64, corners: [f64; 4], on: f64) -> gsk::Path {
    // As many as fit at the end, so none comes or goes on the way
    let (inset, round) = (WAVE + LINE / 2.0, ROUND.min(height / 2.0 - WAVE - LINE / 2.0).max(0.0));
    let around = 2.0 * (width + height - 4.0 * inset - 4.0 * round) + TAU * round;
    let count = (around / LENGTH).round().max(3.0) as usize * STEPS;
    let points: Vec<(f64, f64)> = outline(width, height, inset * on, corners.map(|c| c + (round - c) * on), count).into_iter().enumerate().map(|(i, [x, y, nx, ny])| {
        let out = WAVE * on * (TAU * i as f64 / STEPS as f64).cos();
        (x + nx * out, y + ny * out)
    }).collect();
    let between = |i: usize| { let (a, b) = (points[i % count], points[(i + 1) % count]); (((a.0 + b.0) / 2.0) as f32, ((a.1 + b.1) / 2.0) as f32) };
    let path = gsk::PathBuilder::new();
    let (x, y) = between(count - 1);
    path.move_to(x, y);
    for (i, point) in points.iter().enumerate() { let (x, y) = between(i); path.quad_to(point.0 as f32, point.1 as f32, x, y) }
    path.close();
    path.to_path()
}

mod imp {
    use super::*;
    pub struct Photo {
        pub on: Cell<Spring>,
        /// The large corners are the other two
        pub turned: Cell<bool>,
        pub last: Cell<i64>,
        pub ticking: Cell<bool>,
    }
    impl Default for Photo { fn default() -> Self { Self { on: Cell::new(Spring::new(0.0, motion().fast)), turned: Cell::default(), last: Cell::default(), ticking: Cell::default() } } }
    #[glib::object_subclass]
    impl ObjectSubclass for Photo {
        const NAME: &'static str = "ShellPhoto";
        type Type = super::Photo;
        type ParentType = gtk4::Widget;
        fn class_init(class: &mut Self::Class) {
            class.set_css_name("leaf");
            class.set_layout_manager_type::<gtk4::BinLayout>();
        }
    }
    impl ObjectImpl for Photo { fn dispose(&self) { while let Some(child) = self.obj().first_child() { child.unparent() } } }
    impl WidgetImpl for Photo {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let Some(child) = widget.first_child() else { return };
            let (width, height, on) = (widget.width() as f32, widget.height() as f32, self.on.get().value.max(0.0));
            let (a, b) = if self.turned.get() { (LEAF.1, LEAF.0) } else { LEAF };
            if on < 0.001 {
                let corner = |r: f64| graphene::Size::new(r as f32, r as f32);
                snapshot.push_rounded_clip(&gsk::RoundedRect::new(graphene::Rect::new(0.0, 0.0, width, height), corner(a), corner(b), corner(a), corner(b)));
                widget.snapshot_child(&child, snapshot);
                return snapshot.pop()
            }
            let path = wavy(width.into(), height.into(), [a, b, a, b], on);
            snapshot.push_fill(&path, gsk::FillRule::Winding);
            widget.snapshot_child(&child, snapshot);
            snapshot.pop();
            snapshot.append_stroke(&path, &gsk::Stroke::new((LINE * on) as f32), &widget.color());
        }
    }
}

glib::wrapper! {
    pub struct Photo(ObjectSubclass<imp::Photo>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Photo {
    pub fn new(child: &impl IsA<gtk4::Widget>) -> Self {
        let photo: Self = glib::Object::new();
        child.set_parent(&photo);
        photo
    }
    pub fn set_turned(&self, turned: bool) { if self.imp().turned.replace(turned) != turned { self.queue_draw() } }
    pub fn select(&self, on: bool, animate: bool) {
        let imp = self.imp();
        let (mut spring, to) = (imp.on.get(), if on { 1.0 } else { 0.0 });
        if animate && animated() { spring.target = to } else { spring.jump(to) }
        imp.on.set(spring);
        self.queue_draw();
        if spring.value == spring.target || imp.ticking.replace(true) { return }
        imp.last.set(0);
        self.add_tick_callback(|photo, clock| {
            let (imp, now) = (photo.imp(), clock.frame_time());
            let last = imp.last.replace(now);
            let mut spring = imp.on.get();
            let moving = spring.step(if last == 0 { 0.0 } else { (now - last) as f64 / 1e6 });
            imp.on.set(spring);
            photo.queue_draw();
            imp.ticking.set(moving);
            if moving { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_are_on_the_edge() {
        for corners in [[48.0, 16.0, 48.0, 16.0], [59.0; 4], [0.0; 4]] {
            let points = outline(338.0, 190.0, 7.5, corners, 240);
            assert_eq!((points.len(), points[0]), (240, [169.0, 7.5, 0.0, -1.0]));
            for (i, [x, y, nx, ny]) in points.iter().enumerate() {
                assert!((7.4..=330.6).contains(x) && (7.4..=182.6).contains(y), "{corners:?} {i}: {x} {y}");
                assert!((nx.hypot(*ny) - 1.0).abs() < 1e-9 && nx * (x - 169.0) + ny * (y - 95.0) > 0.0, "{corners:?} {i}: not to the outside");
                let next = points[(i + 1) % 240];
                assert!((next[0] - x).hypot(next[1] - y) < 4.5, "{corners:?} {i}: a gap");
            }
        }
    }
}
