//! A cookie whose size, depth of the waves and rotation move on springs. The fill is the CSS
//! `color`, so the style sheet decides about colors and fades them.
use crate::spring::*;
use gtk4::{glib, gsk, prelude::*, subclass::prelude::*};
use std::{cell::{Cell, RefCell}, f64::consts::TAU};

/// A circle with waves around it
#[derive(Clone, Copy, PartialEq)]
pub struct Shape {
    /// How many waves
    pub lobes: u32,
    /// From one side to the other
    pub size: f64,
    /// How deep the waves are, as a part of the radius
    pub depth: f64,
    /// In radians
    pub turn: f64,
}

/// Waves at once, and how far they go
const WAVES: usize = 3;
const REACH: f64 = 150.0;

mod imp {
    use super::*;
    pub struct Blob {
        pub lobes: Cell<u32>,
        pub springs: Cell<[Spring; 3]>,
        pub last: Cell<i64>,
        pub ticking: Cell<bool>,
        pub fill: Cell<Option<gtk4::gdk::RGBA>>,
        /// Several instead of one
        pub colors: RefCell<Vec<gtk4::gdk::RGBA>>,
        /// How far the waves around it are, and how much is seen of them
        pub waves: Cell<(f64, f64)>,
    }
    impl Default for Blob {
        fn default() -> Self {
            Self {
                lobes: Cell::new(7),
                springs: Cell::new([motion().fast, motion().fast, motion().default].map(|kind| Spring::new(0.0, kind))),
                last: Cell::new(0),
                ticking: Cell::new(false),
                fill: Cell::new(None),
                colors: RefCell::default(),
                waves: Cell::new((0.0, 0.0)),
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
            let (at, seen) = self.waves.get();
            // They start behind the shape and are gone where the text is long. Only in a field, which cuts them off
            if seen > 0.01 { for n in 0..WAVES {
                let way = (at + n as f64 / WAVES as f64).fract();
                let wave = gsk::PathBuilder::new();
                wave.add_circle(&gtk4::graphene::Point::new(cx as f32, cy as f32), (size / 2.0 + way * REACH) as f32);
                let color = widget.color();
                snapshot.append_stroke(&wave.to_path(), &gsk::Stroke::new(3.0), &color.with_alpha((0.5 * seen * (1.0 - way).powi(2)) as f32));
            } }
            let (lobes, steps) = (self.lobes.get() as f64, if size > 100.0 { 360 } else { 120 });
            let path = gsk::PathBuilder::new();
            for i in 0..steps {
                let a = TAU * i as f64 / steps as f64;
                let r = size / 2.0 * (1.0 - depth + depth * (lobes * (a - turn)).cos());
                let (x, y) = ((cx + r * a.sin()) as f32, (cy - r * a.cos()) as f32);
                if i == 0 { path.move_to(x, y) } else { path.line_to(x, y) }
            }
            path.close();
            let (path, colors) = (path.to_path(), self.colors.borrow());
            if colors.len() < 2 { return snapshot.append_fill(&path, gsk::FillRule::Winding, &self.fill.get().unwrap_or(widget.color())) }
            let (r, last) = (size / 2.0 * 0.6, (colors.len() - 1) as f32);
            let stops: Vec<_> = colors.iter().enumerate().map(|(i, color)| gsk::ColorStop::new(i as f32 / last, *color)).collect();
            let point = |by: f64| gtk4::graphene::Point::new((cx + by) as f32, (cy + by) as f32);
            let bounds = gtk4::graphene::Rect::new((cx - size / 2.0) as f32, (cy - size / 2.0) as f32, size as f32, size as f32);
            snapshot.push_fill(&path, gsk::FillRule::Winding);
            snapshot.append_linear_gradient(&bounds, &point(-r), &point(r), &stops);
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    /// The widget. Its node in CSS is `blob`
    pub struct Blob(ObjectSubclass<imp::Blob>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Blob {
    /// It has this shape at once. How much room it gets is up to its size request
    pub fn new(shape: Shape) -> Self {
        let blob: Self = glib::Object::new();
        blob.set_shape(shape, false);
        blob
    }
    /// Instead of the color of the style sheet
    pub fn set_fill(&self, fill: Option<gtk4::gdk::RGBA>) { self.imp().fill.set(fill); self.queue_draw() }
    /// Two or more, from one corner to the other. With less it has the one color
    pub fn set_colors(&self, colors: Vec<gtk4::gdk::RGBA>) { self.imp().colors.replace(colors); self.queue_draw() }
    /// Waves that go out from it: how far they are, where 1 is once all the way, and how much is seen of them from 0 to 1
    pub fn set_waves(&self, at: f64, seen: f64) { if self.imp().waves.replace((at, seen)) != (at, seen) { self.queue_draw() } }
    /// Only turns it, while its size and waves still move
    pub fn turn(&self, turn: f64) {
        let mut springs = self.imp().springs.get();
        springs[2].jump(turn);
        self.imp().springs.set(springs);
        self.queue_draw();
    }
    /// Changes into this shape, on springs if it is `animate`d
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
