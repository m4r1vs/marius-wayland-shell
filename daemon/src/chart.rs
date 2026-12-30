//! A line over time: what has been, up to a dot, and what will come. With a new one each point of it goes to its new
//! place on a spring, so one sees what a choice changes.
use crate::spring::*;
use gtk4::{glib, graphene, gsk, prelude::*, subclass::prelude::*};
use protocol::Chart as Data;
use std::cell::{Cell, OnceCell, RefCell};

/// Of the line, with the space above that the dot needs, and of the texts below it
const PLOT: f64 = 104.0;
const ABOVE: f64 = 9.0;
const TEXTS: f64 = 26.0;
const LINE: f32 = 3.0;
/// The dot, with the ring around it that the style sheet has
const DOT: i32 = 18;

mod imp {
    use super::*;
    pub struct Mark { pub label: gtk4::Label, pub at: Spring, pub strong: bool }
    #[derive(Default)]
    pub struct Chart {
        pub line: RefCell<Vec<Spring>>,
        pub now: Cell<f64>,
        pub marks: RefCell<Vec<Mark>>,
        pub dot: OnceCell<gtk4::Box>,
        pub last: Cell<i64>,
        pub ticking: Cell<bool>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Chart {
        const NAME: &'static str = "ShellChart";
        type Type = super::Chart;
        type ParentType = gtk4::Widget;
        fn class_init(class: &mut Self::Class) { class.set_css_name("chart"); }
    }
    impl ObjectImpl for Chart {
        fn dispose(&self) { while let Some(child) = self.obj().first_child() { child.unparent() } }
    }
    impl Chart {
        /// The height at a place from 0 to 1
        fn y(&self, at: f64) -> f64 {
            let line = self.line.borrow();
            let Some(last) = line.len().checked_sub(1) else { return PLOT };
            let x = (at * last as f64).clamp(0.0, last as f64);
            let (a, b) = (line[x as usize].value, line[(x as usize + 1).min(last)].value);
            ABOVE + (1.0 - (a + (b - a) * x.fract())) * (PLOT - ABOVE)
        }
        /// The line between two places
        fn trace(&self, from: f64, to: f64, width: f64, path: &gsk::PathBuilder) {
            let steps = (self.line.borrow().len().max(2) - 1) as f64;
            let point = |at: f64| graphene::Point::new((at * width) as f32, self.y(at) as f32);
            let p = point(from);
            path.move_to(p.x(), p.y());
            for i in (from * steps) as usize + 1..(to * steps).ceil() as usize { let p = point(i as f64 / steps); path.line_to(p.x(), p.y()) }
            let p = point(to);
            path.line_to(p.x(), p.y());
        }
    }
    impl WidgetImpl for Chart {
        fn measure(&self, orientation: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let size = if orientation == gtk4::Orientation::Horizontal { 0 } else { (PLOT + TEXTS) as i32 };
            (size, size, -1, -1)
        }
        fn size_allocate(&self, width: i32, _: i32, _: i32) {
            let place = |child: &gtk4::Widget, x: f64, y: f64, w: i32, h: i32| child.allocate(w, h, -1, Some(gsk::Transform::new().translate(&graphene::Point::new(x as f32, y as f32))));
            let wide = f64::from(width);
            if let Some(dot) = self.dot.get() {
                let _ = dot.measure(gtk4::Orientation::Vertical, -1);
                let r = f64::from(DOT) / 2.0;
                place(dot.upcast_ref(), (self.now.get() * wide).clamp(r - 3.0, wide - r + 3.0) - r, self.y(self.now.get()) - r, DOT, DOT);
            }
            // The strong ones first. Others only where there is room
            let marks = self.marks.borrow();
            let mut taken: Vec<(f64, f64)> = vec![];
            for mark in marks.iter().filter(|m| m.strong).chain(marks.iter().filter(|m| !m.strong)) {
                let (w, h) = (mark.label.measure(gtk4::Orientation::Horizontal, -1).1, mark.label.measure(gtk4::Orientation::Vertical, -1).1);
                let x = (mark.at.value * wide - f64::from(w) / 2.0).clamp(0.0, (wide - f64::from(w)).max(0.0));
                let free = taken.iter().all(|(from, to)| x > to + 12.0 || x + f64::from(w) + 12.0 < *from);
                mark.label.set_child_visible(free);
                if !free { continue }
                taken.push((x, x + f64::from(w)));
                place(mark.label.upcast_ref(), x, PLOT + TEXTS - f64::from(h), w, h);
            }
        }
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let (width, now) = (f64::from(widget.width()), self.now.get());
            let color = |alpha: f32| widget.color().with_alpha(widget.color().alpha() * alpha);
            if self.line.borrow().len() > 1 {
                // It ends where nothing is left, and only the ground goes on
                let end = { let line = self.line.borrow(); let last = line.len() - 1; line.iter().rposition(|s| s.value > 0.001).map_or(0.0, |p| (p + 1).min(last) as f64 / last as f64).max(now) };
                let all = graphene::Rect::new(0.0, 0.0, width as f32, PLOT as f32);
                let round = graphene::Size::new(12.0, 12.0);
                snapshot.push_rounded_clip(&gsk::RoundedRect::new(all, graphene::Size::zero(), graphene::Size::zero(), round, round));
                for (from, to, alpha) in [(0.0, now, 0.26), (now, 1.0, 0.11)] {
                    if to <= from { continue }
                    let path = gsk::PathBuilder::new();
                    self.trace(from, to, width, &path);
                    path.line_to((to * width) as f32, PLOT as f32);
                    path.line_to((from * width) as f32, PLOT as f32);
                    path.close();
                    snapshot.append_fill(&path.to_path(), gsk::FillRule::Winding, &color(alpha));
                }
                snapshot.append_color(&color(0.3), &graphene::Rect::new(0.0, PLOT as f32 - 1.0, width as f32, 1.0));
                for mark in self.marks.borrow().iter().filter(|m| m.strong) {
                    let (x, y) = ((mark.at.value * width).clamp(1.0, width - 1.0) as f32, self.y(mark.at.value) as f32);
                    if PLOT as f32 - y > 1.0 { snapshot.append_color(&color(0.45), &graphene::Rect::new(x - 1.0, y, 2.0, PLOT as f32 - y)) }
                }
                for (from, to, alpha) in [(now, end, 0.6), (0.0, now, 1.0)] {
                    if to <= from { continue }
                    let (path, stroke) = (gsk::PathBuilder::new(), gsk::Stroke::new(LINE));
                    stroke.set_line_join(gsk::LineJoin::Round);
                    stroke.set_line_cap(gsk::LineCap::Round);
                    // What is only expected
                    if from == now { stroke.set_dash(&[1.0, 7.0]) }
                    self.trace(from, to, width, &path);
                    snapshot.append_stroke(&path.to_path(), &stroke, &color(alpha));
                }
                snapshot.pop();
            }
            self.parent_snapshot(snapshot);
        }
    }
}

glib::wrapper! {
    pub struct Chart(ObjectSubclass<imp::Chart>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Chart {
    pub fn new() -> Self {
        let chart: Self = glib::Object::new();
        let dot = gtk4::Box::builder().css_classes(["now"]).build();
        dot.set_parent(&chart);
        let _ = chart.imp().dot.set(dot);
        chart
    }

    /// `animate`: there was another one before, of the same kind
    pub fn show(&self, data: &Data, animate: bool) {
        let imp = self.imp();
        let still = |value: f64| Spring::new(value, SLOW);
        {
            let mut line = imp.line.borrow_mut();
            let animate = animate && animated() && line.len() == data.line.len();
            if animate { for (spring, to) in line.iter_mut().zip(&data.line) { spring.target = to.clamp(0.0, 1.0) } }
            else { *line = data.line.iter().map(|v| still(v.clamp(0.0, 1.0))).collect() }
            imp.now.set(data.now.clamp(0.0, 1.0));
            if let Some(dot) = imp.dot.get() { dot.set_child_visible(!data.line.is_empty()) }
            let mut marks = imp.marks.borrow_mut();
            while marks.len() > data.marks.len() { if let Some(mark) = marks.pop() { mark.label.unparent() } }
            for (i, new) in data.marks.iter().enumerate() {
                let at = new.at.clamp(0.0, 1.0);
                if i == marks.len() {
                    let label = gtk4::Label::new(None);
                    label.set_parent(self);
                    marks.push(imp::Mark { label, at: still(at), strong: new.strong });
                }
                let mark = &mut marks[i];
                // One that is only a point on the scale does not move
                if animate && mark.strong && new.strong { mark.at.target = at } else { mark.at.jump(at) }
                mark.strong = new.strong;
                mark.label.set_text(&new.text);
                mark.label.set_css_classes(if new.strong { &["mark", "strong"] } else { &["mark"] });
            }
        }
        self.queue_allocate();
        self.queue_draw();
        if !animate || imp.ticking.replace(true) { return }
        imp.last.set(0);
        self.add_tick_callback(|chart, clock| {
            let (imp, now) = (chart.imp(), clock.frame_time());
            let last = imp.last.replace(now);
            let dt = if last == 0 { 0.0 } else { ((now - last) as f64 / 1e6).min(0.05) };
            let mut moving = false;
            for spring in imp.line.borrow_mut().iter_mut() { moving |= spring.step(dt) }
            for mark in imp.marks.borrow_mut().iter_mut() { moving |= mark.at.step(dt) }
            chart.queue_allocate();
            chart.queue_draw();
            imp.ticking.set(moving);
            if moving { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }
}
