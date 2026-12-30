//! Everything that draws a level or a value: rings around icons, radio signal waves, lines between
//! parts of a body, sliders, card brightness bars, and wavy progress bars.
//!
//! Colors come from CSS (`color` for the active part, and `.rest` / `.grip` child nodes where needed).
//! Nothing ticks while idle or while the window is hidden.
use crate::spring::*;
use gtk4::{gdk, glib, graphene::Rect, gsk, prelude::*, subclass::prelude::*};
use protocol::{Form, Level, Link};
use std::{cell::{Cell, OnceCell}, f64::consts::{PI, TAU}};

/// Circular and connection strokes (Material 3)
const RING_THICK: f64 = 4.0;
const RING_SPACE: f64 = 4.0;
const LINK_HIGH: f64 = 3.0;
const LINK_LONG: f64 = 40.0;
const DOTS: f64 = 12.0;
/// For what changes slowly in reality, so that one sees that it does. It never overshoots
const CALM: Kind = (120.0, 1.0);
/// From where on a signal has so many waves
pub const WAVES: [f64; 4] = [0.05, 0.30, 0.55, 0.80];

/// Sliders and linear progress bars (Material 3 tokens)
const TRACK: f64 = 16.0;
const HANDLE: (f64, f64) = (4.0, 44.0);
const HELD: f64 = 2.0;
const GAP: f64 = 6.0;
const INNER: f64 = 2.0;
const STOP: f64 = 4.0;
const FILL_HEIGHT: f64 = 8.0;

const PROG_THICK: f64 = 6.0;
const AMPLITUDE: f64 = 3.0;
const WAVE: f64 = 40.0;
const BREAK: f64 = 4.0;
const ROUND: f64 = 1.75;
const STALLED: f64 = 1.2;

// ---- Rings, signal waves, and connection lines

#[derive(Clone, Copy, PartialEq, Default)]
enum Role { #[default] Rest, Ring, Waves, Dots, Line }

mod stroke_imp {
    use super::*;
    pub struct Stroke {
        pub(super) role: Cell<Role>,
        pub springs: Cell<[Spring; 4]>,
        pub phase: Cell<f64>,
        pub last: Cell<i64>,
        pub ticking: Cell<bool>,
        pub waits: Cell<bool>,
    }
    impl Default for Stroke {
        fn default() -> Self {
            Self {
                role: Cell::default(),
                springs: Cell::new([Spring::new(0.0, CALM); 4]),
                phase: Cell::new(0.0),
                last: Cell::new(0),
                ticking: Cell::new(false),
                waits: Cell::new(false),
            }
        }
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Stroke {
        const NAME: &'static str = "ShellStroke";
        type Type = super::Stroke;
        type ParentType = gtk4::Widget;
        fn class_init(class: &mut Self::Class) { class.set_css_name("stroke"); }
    }
    impl ObjectImpl for Stroke {}
    impl WidgetImpl for Stroke {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let (w, h, color) = (f64::from(widget.width()), f64::from(widget.height()), widget.color());
            let [first, second, third, fourth] = self.springs.get().map(|s| s.value);
            let pen = |thick: f64| { let pen = gsk::Stroke::new(thick as f32); pen.set_line_cap(gsk::LineCap::Round); pen };
            // An angle begins at the top and goes with the clock
            let arc = |(cx, cy): (f64, f64), r: f64, from: f64, to: f64| {
                let (path, steps) = (gsk::PathBuilder::new(), ((to - from).abs() * r / 2.0).ceil().max(2.0) as usize);
                for i in 0..=steps {
                    let a = from + (to - from) * i as f64 / steps as f64;
                    let (x, y) = ((cx + r * a.sin()) as f32, (cy - r * a.cos()) as f32);
                    if i == 0 { path.move_to(x, y) } else { path.line_to(x, y) }
                }
                path.to_path()
            };
            match self.role.get() {
                role @ (Role::Ring | Role::Rest) => {
                    let r = (w.min(h) - RING_THICK) / 2.0;
                    // The ends are round, which is half of the line on each side
                    let (end, space) = (TAU * first.clamp(0.0, 1.0), (RING_SPACE + RING_THICK) / r);
                    let (from, to) = match role {
                        Role::Ring if end < 0.01 => return,
                        Role::Ring => (0.0, end),
                        _ if end < 0.01 => (0.0, TAU),
                        _ => (end + space, TAU - space),
                    };
                    if to > from { snapshot.append_stroke(&arc((w / 2.0, h / 2.0), r, from, to), &pen(RING_THICK), &color) }
                }
                Role::Waves => {
                    let thick = h * 0.115;
                    let (at, most) = ((w / 2.0, h * 0.84), h * 0.72);
                    for (n, lit) in [first, second, third, fourth].into_iter().enumerate() {
                        let color = color.with_alpha(color.alpha() * (0.28 + 0.72 * lit.clamp(0.0, 1.0)) as f32);
                        if n == 0 {
                            let dot = gsk::PathBuilder::new();
                            dot.add_circle(&gtk4::graphene::Point::new(at.0 as f32, at.1 as f32), (thick * 0.95) as f32);
                            snapshot.append_fill(&dot.to_path(), gsk::FillRule::Winding, &color);
                        } else { snapshot.append_stroke(&arc(at, most * n as f64 / 3.0, -PI / 4.0, PI / 4.0), &pen(thick), &color) }
                    }
                }
                Role::Dots => {
                    let from = if first < 0.01 { 0.0 } else { first * w + RING_SPACE + RING_THICK };
                    let count = ((w - RING_THICK) / DOTS).floor();
                    let side = (w - count * DOTS) / 2.0;
                    let dots = gsk::PathBuilder::new();
                    for n in 0..=count as usize {
                        let x = side + n as f64 * DOTS;
                        if x >= from { dots.add_circle(&gtk4::graphene::Point::new(x as f32, (h / 2.0) as f32), (RING_THICK / 2.0) as f32) }
                    }
                    snapshot.append_fill(&dots.to_path(), gsk::FillRule::Winding, &color);
                }
                Role::Line => {
                    let (from, to) = (RING_THICK / 2.0, RING_THICK / 2.0 + (w - RING_THICK) * first.clamp(0.0, 1.0));
                    if first < 0.01 { return }
                    let hole = 20.0 * third;
                    let part = |from: f64, to: f64| {
                        if to - from < 1.0 { return }
                        let (path, steps) = (gsk::PathBuilder::new(), ((to - from) / 2.0).ceil() as usize);
                        for i in 0..=steps {
                            let x = from + (to - from) * i as f64 / steps as f64;
                            let calm = ((x - from).min(to - x) / (LINK_LONG / 2.0)).clamp(0.0, 1.0);
                            let y = h / 2.0 + LINK_HIGH * second * calm * (TAU * (x / LINK_LONG - self.phase.get())).sin();
                            if i == 0 { path.move_to(x as f32, y as f32) } else { path.line_to(x as f32, y as f32) }
                        }
                        snapshot.append_stroke(&path.to_path(), &pen(RING_THICK), &color);
                    };
                    if hole < 0.5 { part(from, to) } else { part(from, w / 2.0 - hole); part(w / 2.0 + hole, to) }
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Stroke(ObjectSubclass<stroke_imp::Stroke>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Stroke {
    fn new(role: Role, class: &str) -> Self {
        let stroke: Self = glib::Object::builder().property("can-target", false).build();
        stroke.imp().role.set(role);
        stroke.add_css_class(class);
        stroke
    }
    fn set(&self, to: [f64; 4], waits: bool, animate: bool) {
        let imp = self.imp();
        let mut springs = imp.springs.get();
        for (spring, to) in springs.iter_mut().zip(to) { if animate && animated() { spring.target = to } else { spring.jump(to) } }
        imp.springs.set(springs);
        imp.waits.set(waits && animated());
        self.queue_draw();
        if !imp.waits.get() && springs.iter().all(|s| s.value == s.target) || imp.ticking.replace(true) { return }
        imp.last.set(0);
        self.add_tick_callback(|stroke, clock| {
            let (imp, now) = (stroke.imp(), clock.frame_time());
            let last = imp.last.replace(now);
            let dt = if last == 0 { 0.0 } else { ((now - last) as f64 / 1e6).min(0.05) };
            let mut springs = imp.springs.get();
            let moving = springs.iter_mut().fold(false, |moving, s| s.step(dt) | moving);
            imp.springs.set(springs);
            let waves = imp.waits.get() || springs[1].value > 0.01 && imp.role.get() == Role::Line;
            if waves { imp.phase.set((imp.phase.get() + dt).fract()) }
            stroke.queue_draw();
            let going = moving || imp.waits.get();
            imp.ticking.set(going);
            if going { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }
}

/// Around what is in the middle of it. All of it is an overlay of that
pub struct Ring { rest: Stroke, active: Stroke }
impl Ring {
    pub fn new(around: &gtk4::Overlay) -> Self {
        let ring = Self { rest: Stroke::new(Role::Rest, "rest"), active: Stroke::new(Role::Ring, "level") };
        for part in [&ring.rest, &ring.active] { around.add_overlay(part) }
        ring
    }
    pub fn show(&self, level: Option<&Level>, animate: bool) {
        let level = level.filter(|l| l.form == Form::Ring);
        let animate = animate && self.active.is_visible();
        for part in [&self.rest, &self.active] { part.set_visible(level.is_some()) }
        let Some(level) = level else { return };
        if level.low { self.active.add_css_class("low") } else { self.active.remove_css_class("low") }
        for part in [&self.rest, &self.active] { part.set([level.value.clamp(0.0, 1.0), 0.0, 0.0, 0.0], false, animate) }
    }
}

/// The waves of a signal, as an icon of this size
pub struct Signal { pub root: Stroke }
impl Signal {
    pub fn new(size: i32) -> Self {
        let root = Stroke::new(Role::Waves, "signal");
        root.set_size_request(size, size);
        root.set_halign(gtk4::Align::Center);
        root.set_valign(gtk4::Align::Center);
        Self { root }
    }
    pub fn show(&self, level: Option<&Level>, animate: bool) {
        let level = level.filter(|l| l.form == Form::Signal);
        self.root.set_visible(level.is_some());
        if let Some(level) = level { self.root.set(WAVES.map(|from| if level.value > from { 1.0 } else { 0.0 }), false, animate) }
    }
}

/// Between two things. It is a wave while they connect, a line once connected, and broken on failure
pub struct Line { pub root: gtk4::Overlay, dots: Stroke, line: Stroke, cross: gtk4::Label }
impl Line {
    pub fn new(cross: &str) -> Self {
        let line = Self {
            root: gtk4::Overlay::builder().css_classes(["line"]).hexpand(true).build(),
            dots: Stroke::new(Role::Dots, "rest"),
            line: Stroke::new(Role::Line, "level"),
            cross: gtk4::Label::builder().label(cross).css_classes(["cross"]).halign(gtk4::Align::Center).valign(gtk4::Align::Center).build(),
        };
        line.root.set_child(Some(&line.dots));
        line.root.add_overlay(&line.line);
        line.root.add_overlay(&line.cross);
        line
    }
    pub fn show(&self, link: Link, animate: bool) {
        let (to, wave, broken) = match link { Link::None | Link::Open => (0.0, 1.0, 0.0), Link::Busy => (1.0, 1.0, 0.0), Link::Done => (1.0, 0.0, 0.0), Link::Failed => (1.0, 0.0, 1.0) };
        self.root.set_opacity(if link == Link::None { 0.0 } else { 1.0 });
        self.cross.set_opacity(broken);
        if link == Link::Failed { self.root.add_css_class("failed") } else { self.root.remove_css_class("failed") }
        for part in [&self.dots, &self.line] { part.set([to, wave, broken, 0.0], link == Link::Busy, animate) }
    }
}

// ---- Sliders, card brightness bars, and progress lines

#[derive(Clone, Copy, PartialEq, Default)]
pub enum MeterKind {
    /// A track with a handle
    #[default]
    Slider,
    /// A compact brightness bar at the bottom of a card, strictly below the room name
    Fill,
    /// How far something is. It is a wave while that moves, and flat while nothing happens
    Line,
}

mod meter_imp {
    use super::*;
    pub struct Meter {
        pub kind: Cell<MeterKind>,
        pub from: Cell<Spring>,
        pub to: Cell<Spring>,
        pub grip: Cell<Spring>,
        pub wave: Cell<Spring>,
        pub known: Cell<bool>,
        pub phase: Cell<f64>,
        pub quiet: Cell<f64>,
        pub round: Cell<f64>,
        pub last: Cell<i64>,
        pub ticking: Cell<bool>,
        pub rest: OnceCell<gtk4::Box>,
        pub handle: OnceCell<gtk4::Box>,
    }
    impl Default for Meter {
        fn default() -> Self {
            Self {
                kind: Cell::default(),
                from: Cell::new(Spring::new(0.0, SCROLL)),
                to: Cell::new(Spring::new(0.0, SCROLL)),
                grip: Cell::new(Spring::new(HANDLE.0, motion().fast)),
                wave: Cell::new(Spring::new(0.0, CALM)),
                known: Cell::new(true),
                phase: Cell::default(),
                quiet: Cell::default(),
                round: Cell::default(),
                last: Cell::default(),
                ticking: Cell::default(),
                rest: OnceCell::new(),
                handle: OnceCell::new(),
            }
        }
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Meter {
        const NAME: &'static str = "ShellMeter";
        type Type = super::Meter;
        type ParentType = gtk4::Widget;
        fn class_init(class: &mut Self::Class) { class.set_css_name("meter"); }
    }
    impl ObjectImpl for Meter {
        fn constructed(&self) {
            self.parent_constructed();
            for (cell, class) in [(&self.rest, "rest"), (&self.handle, "grip")] {
                let node = gtk4::Box::builder().css_classes([class]).build();
                node.set_parent(&*self.obj());
                node.set_child_visible(false);
                let _ = cell.set(node);
            }
        }
        fn dispose(&self) { while let Some(child) = self.obj().first_child() { child.unparent() } }
    }
    impl WidgetImpl for Meter {
        fn measure(&self, orientation: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let size = match (self.kind.get(), orientation) {
                (MeterKind::Slider, gtk4::Orientation::Vertical) => HANDLE.1,
                (MeterKind::Slider, _) => 120.0,
                (MeterKind::Fill, gtk4::Orientation::Vertical) => FILL_HEIGHT,
                (MeterKind::Line, gtk4::Orientation::Vertical) => PROG_THICK + 2.0 * AMPLITUDE,
                _ => 0.0,
            };
            (size as i32, size as i32, -1, -1)
        }
        fn size_allocate(&self, _: i32, _: i32, _: i32) {}
        fn map(&self) { self.parent_map(); self.obj().start() }
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let (on, rest, grip) = (widget.color(), self.rest.get().expect("rest").color(), self.handle.get().expect("grip").color());
            let (w, h, from, to) = (widget.width() as f64, widget.height() as f64, self.from.get().value, self.to.get().value);
            match self.kind.get() {
                MeterKind::Slider => {
                    let (wide, y) = (self.grip.get().value, (h - TRACK) / 2.0);
                    let x = HANDLE.0 / 2.0 + to * (w - HANDLE.0);
                    let (left, right) = (x - wide / 2.0 - GAP, x + wide / 2.0 + GAP);
                    bar(snapshot, (0.0, y, left, TRACK), (TRACK / 2.0, INNER), &on);
                    bar(snapshot, (right, y, w - right, TRACK), (INNER, TRACK / 2.0), &rest);
                    if w - right > TRACK { bar(snapshot, (w - GAP - STOP, (h - STOP) / 2.0, STOP, STOP), (STOP / 2.0, STOP / 2.0), &on) }
                    bar(snapshot, (x - wide / 2.0, (h - HANDLE.1) / 2.0, wide, HANDLE.1), (wide / 2.0, wide / 2.0), &grip);
                }
                MeterKind::Fill => {
                    // Clean horizontal M3 track strictly below the room title so the fill edge never crosses text
                    let radius = h / 2.0;
                    bar(snapshot, (0.0, 0.0, w, h), (radius, radius), &rest);
                    let fill = (w * to.clamp(0.0, 1.0)).max(0.0);
                    if fill > 0.5 { bar(snapshot, (0.0, 0.0, fill.max(h), h), (radius, radius), &on) }
                    if w - fill > h + STOP {
                        bar(snapshot, (w - radius - STOP / 2.0, (h - STOP) / 2.0, STOP, STOP), (STOP / 2.0, STOP / 2.0), &on);
                    }
                }
                MeterKind::Line => {
                    let (y, end) = (h / 2.0, PROG_THICK / 2.0);
                    let at = |part: f64| end + part * (w - PROG_THICK);
                    let high = self.wave.get().value * AMPLITUDE * (at(to) - at(from)).clamp(0.0, WAVE) / WAVE;
                    let stroke = gsk::Stroke::new(PROG_THICK as f32);
                    stroke.set_line_cap(gsk::LineCap::Round);
                    stroke.set_line_join(gsk::LineJoin::Round);
                    let line = |x0: f64, x1: f64, high: f64, color: &gdk::RGBA| {
                        let path = gsk::PathBuilder::new();
                        let wave = |x: f64| (y + high * ((x / WAVE - self.phase.get()) * TAU).sin()) as f32;
                        path.move_to(x0 as f32, wave(x0));
                        let mut x = x0;
                        while high > 0.01 && x + 2.0 < x1 { x += 2.0; path.line_to(x as f32, wave(x)) }
                        path.line_to(x1 as f32 + 0.01, wave(x1));
                        snapshot.append_stroke(&path.to_path(), &stroke, color);
                    };
                    let apart = PROG_THICK + BREAK;
                    if at(from) - apart > end && from > 0.0 { line(end, at(from) - apart, 0.0, &rest) }
                    if at(to) + apart < w - end { line(at(to) + apart, w - end, 0.0, &rest) }
                    if self.known.get() && at(to) + apart < w - end { bar(snapshot, (w - end - STOP / 2.0, y - STOP / 2.0, STOP, STOP), (STOP / 2.0, STOP / 2.0), &on) }
                    if self.known.get() || to - from > 0.002 { line(at(from), at(to), high, &on) }
                }
            }
        }
    }
}

fn bar(snapshot: &gtk4::Snapshot, (x, y, w, h): (f64, f64, f64, f64), (left, right): (f64, f64), color: &gdk::RGBA) {
    if w <= 0.0 { return }
    let corner = |r: f64| { let r = r.min(w / 2.0).min(h / 2.0) as f32; gtk4::graphene::Size::new(r, r) };
    let (l, r) = (corner(left), corner(right));
    let at = Rect::new(x as f32, y as f32, w as f32, h as f32);
    snapshot.push_rounded_clip(&gsk::RoundedRect::new(at, l, r, r, l));
    snapshot.append_color(color, &at);
    snapshot.pop();
}

glib::wrapper! {
    pub struct Meter(ObjectSubclass<meter_imp::Meter>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Meter {
    pub fn new(kind: MeterKind) -> Self {
        let meter: Self = glib::Object::new();
        meter.imp().kind.set(kind);
        meter.add_css_class(match kind { MeterKind::Slider => "slider", MeterKind::Fill => "fill", MeterKind::Line => "line" });
        meter
    }

    /// From 0 to 1, or less than 0 if nobody knows
    pub fn set(&self, part: f64, animate: bool) {
        let imp = self.imp();
        let (known, was) = (part >= 0.0, imp.known.replace(part >= 0.0));
        if known {
            let (mut from, mut to) = (imp.from.get(), imp.to.get());
            if to.target != part || !was { imp.quiet.set(0.0) }
            if animate { (from.target, to.target) = (0.0, part.min(1.0)) } else { from.jump(0.0); to.jump(part.min(1.0)) }
            imp.from.set(from);
            imp.to.set(to);
        } else if was { imp.round.set(0.0) }
        self.queue_draw();
        self.start();
    }
    /// The handle is thin while it is held
    pub fn hold(&self, held: bool) {
        let mut grip = self.imp().grip.get();
        grip.target = if held { HELD } else { HANDLE.0 };
        self.imp().grip.set(grip);
        self.start();
    }
    /// Which value a place on its track is, from 0 to 1
    pub fn part_at(&self, x: f64) -> f64 { ((x - HANDLE.0 / 2.0) / (self.width() as f64 - HANDLE.0).max(1.0)).clamp(0.0, 1.0) }

    fn start(&self) {
        let imp = self.imp();
        if !animated() {
            for spring in [&imp.from, &imp.to, &imp.grip] { let mut s = spring.get(); s.jump(s.target); spring.set(s) }
            if !imp.known.get() { imp.from.set(Spring::new(0.3, SCROLL)); imp.to.set(Spring::new(0.7, SCROLL)) }
            return self.queue_draw();
        }
        if !self.is_mapped() || imp.ticking.replace(true) { return }
        imp.last.set(0);
        self.add_tick_callback(|meter, clock| {
            let going = meter.step(clock.frame_time());
            meter.imp().ticking.set(going);
            meter.queue_draw();
            if going { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }

    fn step(&self, now: i64) -> bool {
        let imp = self.imp();
        if !self.is_mapped() { return false }
        let last = imp.last.replace(now);
        let dt = if last == 0 { 0.0 } else { ((now - last) as f64 / 1e6).min(0.05) };
        let step = |spring: &Cell<Spring>| { let mut s = spring.get(); let going = s.step(dt); spring.set(s); going };
        if !imp.known.get() {
            let at = imp.round.replace(imp.round.get() + dt) / ROUND;
            let ease = |t: f64| { let t = t.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) };
            let t = at.fract();
            imp.from.set(Spring::new(ease(t * 1.5 - 0.5), SCROLL));
            imp.to.set(Spring::new(ease(t * 1.5), SCROLL));
        }
        let mut going = step(&imp.from) | step(&imp.to) | step(&imp.grip);
        if imp.kind.get() == MeterKind::Line {
            imp.quiet.set(imp.quiet.get() + dt);
            let ends = imp.known.get() && imp.to.get().target >= 1.0;
            let moves = !imp.known.get() || imp.quiet.get() < STALLED && !ends;
            let mut wave = imp.wave.get();
            wave.target = if moves { 1.0 } else { 0.0 };
            imp.wave.set(wave);
            imp.phase.set((imp.phase.get() + dt * wave.value).fract());
            going |= step(&imp.wave) | moves;
        }
        going
    }
}
