//! All of the monitor, transparent. The surface never changes its size, so a menu can become wider or higher without
//! a frame in which it is somewhere else. Its child begins at the same height whatever is in it.
use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, OnceCell};

/// From the edges of the monitor, if it is small
pub const EDGE: i32 = 24;

mod imp {
    use super::*;
    #[derive(Default)]
    pub struct Canvas {
        /// What is centered on the monitor. A child of another height still begins where this one would
        pub usual: Cell<i32>,
        /// Clicks go through all of it
        pub quiet: Cell<bool>,
        pub region: Cell<Option<(i32, i32, i32, i32)>>,
        pub size: Cell<(i32, i32)>,
        pub resized: OnceCell<Box<dyn Fn()>>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "ShellCanvas";
        type Type = super::Canvas;
        type ParentType = gtk4::Widget;
    }
    impl ObjectImpl for Canvas {
        fn dispose(&self) { while let Some(child) = self.obj().first_child() { child.unparent() } }
    }
    impl WidgetImpl for Canvas {
        fn measure(&self, _: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) { (0, 0, -1, -1) }
        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let Some(child) = self.obj().first_child() else { return };
            let w = child.measure(gtk4::Orientation::Horizontal, -1).1;
            let h = child.measure(gtk4::Orientation::Vertical, w).1;
            let (x, y) = ((width - w) / 2, self.obj().top(height));
            child.allocate(w, h, -1, Some(gsk::Transform::new().translate(&graphene::Point::new(x as f32, y as f32))));
            self.obj().let_through((x, y, w, h));
            if self.size.replace((width, height)) != (width, height) && let Some(resized) = self.resized.get() { resized() }
        }
    }
}

glib::wrapper! {
    /// The widget, for a window that is anchored to all edges
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Canvas {
    /// `usual` is the height of a child that is in the middle of the monitor
    pub fn new(child: &impl IsA<gtk4::Widget>, usual: i32) -> Self {
        let canvas: Self = glib::Object::new();
        canvas.imp().usual.set(usual);
        child.set_parent(&canvas);
        canvas
    }
    /// `f` runs while it is laid out, so it cannot change widgets itself
    pub fn connect_resized(&self, f: impl Fn() + 'static) { let _ = self.imp().resized.set(Box::new(f)); }
    /// Of the monitor. Before the first window, one that is likely
    pub fn size(&self) -> (i32, i32) { Some(self.imp().size.get()).filter(|(w, _)| *w > 0).unwrap_or((1920, 1080)) }
    /// Where the child begins
    pub fn top(&self, height: i32) -> i32 { ((height - self.imp().usual.get()) / 2).max(EDGE) }

    /// With it, clicks go through the child as well
    pub fn set_quiet(&self, quiet: bool) {
        if self.imp().quiet.replace(quiet) != quiet { let last = self.imp().region.take(); if let Some(at) = last { self.let_through(at) } }
    }
    /// Everywhere but in the menu the pointer reaches the windows below
    fn let_through(&self, at: (i32, i32, i32, i32)) {
        let Some(surface) = self.native().and_then(|n| n.surface()) else { return };
        if self.imp().region.replace(Some(at)) == Some(at) { return }
        let (x, y, w, h) = at;
        surface.set_input_region(Some(&if self.imp().quiet.get() { gtk4::cairo::Region::create() } else { gtk4::cairo::Region::create_rectangle(&gdk::cairo::RectangleInt::new(x, y, w, h)) }));
    }
}
