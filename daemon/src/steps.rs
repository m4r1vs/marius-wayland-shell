//! What something goes through, as a row of small shapes. A step that waits is a dot, one that runs is a cookie that turns,
//! and it settles into a circle with how it ended. So the eye finds what goes on without reading.
use crate::{blob::{Blob, Shape}, spring::animated};
use gtk4::prelude::*;
use protocol::{Progress, Step};
use std::cell::{Cell, RefCell};

/// Of one step, and of the shape in it
const SIDE: i32 = 20;
const FULL: f64 = 18.0;

pub struct Steps { pub root: gtk4::Box, all: RefCell<Vec<One>> }
struct One { root: gtk4::Overlay, blob: Blob, sign: gtk4::Label, state: Cell<Progress> }

fn shape(state: Progress, turn: f64) -> Shape {
    let (size, depth) = match state { Progress::Waiting | Progress::Skipped => (7.0, 0.0), Progress::Running => (FULL, 0.13), _ => (FULL, 0.0) };
    Shape { lobes: 6, size, depth, turn }
}
fn look(state: Progress) -> (&'static str, &'static str) {
    match state {
        Progress::Waiting => ("waiting", ""),
        Progress::Running => ("running", ""),
        Progress::Done => ("done", "󰄬"),
        Progress::Failed => ("failed", "󰅖"),
        Progress::Warning => ("warning", "󱈸"),
        Progress::Skipped => ("skipped", ""),
        Progress::Manual => ("manual", "󰐊"),
    }
}

impl One {
    fn new() -> Self {
        let blob = Blob::new(shape(Progress::Waiting, 0.0));
        blob.set_size_request(SIDE, SIDE);
        let root = gtk4::Overlay::builder().child(&blob).valign(gtk4::Align::Center).build();
        let sign = gtk4::Label::new(None);
        root.add_overlay(&sign);
        Self { root, blob, sign, state: Cell::new(Progress::Waiting) }
    }
    fn set(&self, state: Progress, animate: bool) {
        let before = self.state.replace(state);
        let (class, sign) = look(state);
        self.root.set_css_classes(&["step", class]);
        // What it was fades out, so the sign stays until then
        if !sign.is_empty() { self.sign.set_text(sign) }
        if !animate || before != state { self.blob.set_shape(shape(state, 0.0), animate) }
    }
}

impl Steps {
    pub fn new() -> Self { Self { root: gtk4::Box::builder().css_classes(["steps"]).spacing(3).valign(gtk4::Align::Center).visible(false).build(), all: RefCell::default() } }
    /// `animate`: they are those of the same thing as before
    pub fn set(&self, steps: &[Step], animate: bool) {
        self.root.set_visible(!steps.is_empty());
        let mut all = self.all.borrow_mut();
        let known = all.len();
        while all.len() < steps.len() { let one = One::new(); self.root.append(&one.root); all.push(one) }
        for (n, one) in all.iter().enumerate() {
            one.root.set_visible(n < steps.len());
            if let Some(step) = steps.get(n) { one.set(step.state, animate && n < known) }
        }
    }
    pub fn running(&self) -> bool { self.root.get_visible() && self.all.borrow().iter().any(|one| one.root.get_visible() && one.state.get() == Progress::Running) }
    pub fn turn(&self, turn: f64) {
        if !animated() { return }
        for one in self.all.borrow().iter().filter(|one| one.root.get_visible() && one.state.get() == Progress::Running) { one.blob.turn(turn) }
    }
}
