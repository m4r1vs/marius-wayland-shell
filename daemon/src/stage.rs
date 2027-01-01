//! A viewport that puts its children at exact places, as each of them is on a spring. GtkListView
//! only knows the heights of the rows it has drawn, so it cannot scroll or move them smoothly.
use gtk4::{glib, graphene, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, RefCell};

/// A place on a [`Stage`], from its upper left corner
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rect { /** From the left */ pub x: f64, /** From the top */ pub y: f64, /** Width */ pub w: f64, /** Height */ pub h: f64 }

mod imp {
    use super::*;
    #[derive(Default)]
    pub struct Stage {
        pub width: Cell<i32>,
        pub height: Cell<i32>,
        pub scroll: Cell<f64>,
        pub places: RefCell<Vec<(gtk4::Widget, Rect)>>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Stage {
        const NAME: &'static str = "ShellStage";
        type Type = super::Stage;
        type ParentType = gtk4::Widget;
        fn class_init(class: &mut Self::Class) { class.set_css_name("stage"); }
    }
    impl ObjectImpl for Stage {
        fn dispose(&self) { while let Some(child) = self.obj().first_child() { child.unparent() } }
    }
    impl WidgetImpl for Stage {
        fn measure(&self, orientation: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let size = if orientation == gtk4::Orientation::Horizontal { self.width.get() } else { self.height.get() };
            (size, size, -1, -1)
        }
        fn size_allocate(&self, _: i32, _: i32, _: i32) {
            for (child, r) in self.places.borrow().iter() {
                // GTK asks for the size of a child first
                let _ = child.measure(gtk4::Orientation::Vertical, r.w as i32);
                let at = graphene::Point::new(r.x as f32, (r.y - self.scroll.get()) as f32);
                child.allocate(r.w as i32, r.h as i32, -1, Some(gsk::Transform::new().translate(&at)));
            }
        }
    }
}

glib::wrapper! {
    /// The widget. Its node in CSS is `stage`
    pub struct Stage(ObjectSubclass<imp::Stage>)
        @extends gtk4::Widget, @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Stage {
    /// Without children and without a size. What does not fit into it is cut off
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let stage: Self = glib::Object::new();
        stage.set_overflow(gtk4::Overflow::Hidden);
        stage
    }
    /// It is not seen before it has a place
    pub fn add(&self, child: &impl IsA<gtk4::Widget>) { child.set_parent(self) }
    /// How large the stage is, whatever is on it
    pub fn resize(&self, width: i32, height: i32) {
        let imp = self.imp();
        if (imp.width.replace(width), imp.height.replace(height)) != (width, height) { self.queue_resize() }
    }
    /// Where each child is, all of them at once, and how far down it is scrolled. A child that is not in there keeps no place, so hide it
    pub fn place(&self, scroll: f64, places: Vec<(gtk4::Widget, Rect)>) {
        let imp = self.imp();
        imp.scroll.set(scroll);
        *imp.places.borrow_mut() = places;
        self.queue_allocate();
    }
}
