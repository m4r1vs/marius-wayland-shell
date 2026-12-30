//! A cookie whose size, depth of the waves and rotation move on springs. The fill is the CSS
//! `color`, so the style sheet decides about colors and fades them.
use crate::spring::*;
use gtk4::{glib, gsk, prelude::*, subclass::prelude::*};
use std::{cell::Cell, f64::consts::TAU};

#[derive(Clone, Copy, PartialEq)]
pub struct Shape {
    pub lobes: u32,
    pub size: f64,
    pub depth: f64,
    pub turn: f64,
}

mod imp {
    use super::*;
    pub struct Blob {
        pub lobes: Cell<u32>,
        pub springs: Cell<[Spring; 3]>,
        pub last: Cell<i64>,
        pub ticking: Cell<bool>,
        pub fill: Cell<Option<gtk4::gdk::RGBA>>,
    }
    impl Default for Blob {
        fn default() -> Self {
            Self {
                lobes: Cell::new(7),
                springs: Cell::new([motion().fast, motion().fast, motion().default].map(|kind| Spring::new(0.0, kind))),
                last: Cell::new(0),
                ticking: Cell::new(false),
                fill: Cell::new(None),
            }
        }
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Blob {
        const NAME: &'static str = "ShellBlob";
        type Type = super::Blob;
        type ParentType = gtk4::Widget;
        fn class_init(class: &mut Self::Class) {
            class.set_css_name("blob");
        }
    }
    impl ObjectImpl for Blob {}
    impl WidgetImpl for Blob {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let [size, depth, turn] = self.springs.get().map(|s| s.value);
            let (cx, cy) = (widget.width() as f64 / 2.0, widget.height() as f64 / 2.0);
            let (lobes, steps) = (self.lobes.get() as f64, if size > 100.0 { 360 } else { 120 });
            let path = gsk::PathBuilder::new();
            for i in 0..steps {
                let a = TAU * i as f64 / steps as f64;
                let r = size / 2.0 * (1.0 - depth + depth * (lobes * (a - turn)).cos());
                let (x, y) = ((cx + r * a.sin()) as f32, (cy - r * a.cos()) as f32);
                if i == 0 { path.move_to(x, y) } else { path.line_to(x, y) }
            }
            path.close();
            snapshot.append_fill(&path.to_path(), gsk::FillRule::Winding, &self.fill.get().unwrap_or(widget.color()));
        }
    }
}

glib::wrapper! {
    pub struct Blob(ObjectSubclass<imp::Blob>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Blob {
    pub fn new(shape: Shape) -> Self {
        let blob: Self = glib::Object::new();
        blob.set_shape(shape, false);
        blob
    }
    /// Instead of the color of the style sheet
    pub fn set_fill(&self, fill: Option<gtk4::gdk::RGBA>) { self.imp().fill.set(fill); self.queue_draw() }
    pub fn set_shape(&self, shape: Shape, animate: bool) {
        let imp = self.imp();
        imp.lobes.set(shape.lobes);
        let mut springs = imp.springs.get();
        for (i, (spring, to)) in springs.iter_mut().zip([shape.size, shape.depth, shape.turn]).enumerate() {
            if !animate || !animated() { spring.jump(to) } else if i == 2 { spring.turn(to) } else { spring.target = to }
        }
        imp.springs.set(springs);
        self.queue_draw();
        if springs.iter().all(|s| s.value == s.target) || imp.ticking.replace(true) {
            return;
        }
        imp.last.set(0);
        self.add_tick_callback(|blob, clock| {
            let (imp, now) = (blob.imp(), clock.frame_time());
            let last = imp.last.replace(now);
            let mut springs = imp.springs.get();
            let dt = if last == 0 { 0.0 } else { (now - last) as f64 / 1e6 };
            // `|` and not `||`: every spring has to move
            let moving = springs.iter_mut().fold(false, |moving, s| s.step(dt) | moving);
            imp.springs.set(springs);
            blob.queue_draw();
            imp.ticking.set(moving);
            if moving { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }
}
