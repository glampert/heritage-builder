use std::any::Any;

use common::Vec2;
use egui::{Sense, vec2};

use super::{UiWidget, UiWidgetContext, UiWidgetGroup, WidgetUid, widget_id};
use crate::ui::{UiString, immediate};

// ----------------------------------------------
// UiScrollFrame
// ----------------------------------------------

// A widget group in a rect of its own size whose contents scroll up and down when they're taller
// than it (the wheel over it, or its bar): a card's list that would otherwise be cut short (the City
// book's Needs attention). A width or height of 0 takes the container's. A labeled one adds its
// label to its widgets' paths. Its scroll position is egui's, by its type, label and number (built
// with it), so a rebuild starts it at the top. Its widgets scrolled out of its view are recorded
// as not visible, as in a window that scrolls.
pub struct UiScrollFrame {
    label: UiString,
    uid: WidgetUid,
    contents: UiWidgetGroup,
    size: Vec2,
}

impl UiWidget for UiScrollFrame {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn draw(&mut self, context: &mut dyn UiWidgetContext) {
        debug_assert!(context.is_inside_widget_window());

        let ui_sys = context.ui_sys();
        let rect = ui_sys.with_ui(|ui| {
            let available = immediate::fill_size(ui);
            let size = vec2(
                if self.size.x > 0.0 { self.size.x } else { available.x.max(1.0) },
                if self.size.y > 0.0 { self.size.y } else { available.y.max(1.0) },
            );
            ui.allocate_exact_size(size, Sense::hover()).0
        });
        let id = widget_id::<Self>(&self.uid, self.label.id_source());
        let _path = (!self.label.is_empty()).then(|| immediate::path_scope(ui_sys, self.label.resolve()));
        ui_sys.draw_at(rect, |ui_sys| {
            ui_sys.with_parent_ui(|parent| {
                // It takes its whole rect (auto_shrink off), its bar included.
                egui::ScrollArea::vertical()
                    .id_salt(id)
                    .auto_shrink([false, false])
                    .max_height(rect.height())
                    .show(parent, |ui| ui_sys.ui_scope(ui, |_| self.contents.draw(context)));
            });
        });
    }

    fn measure(&self, _context: &dyn UiWidgetContext) -> Vec2 {
        self.size
    }

    fn label(&self) -> &str {
        self.label.resolve()
    }
}

impl UiScrollFrame {
    // `contents` in a rect `size` points large (0: the container's).
    pub fn new(contents: UiWidgetGroup, size: Vec2) -> Self {
        Self { label: UiString::default(), uid: WidgetUid::new(), contents, size }
    }

    // Names it in its widgets' paths.
    pub fn with_label(mut self, label: impl Into<UiString>) -> Self {
        self.label = label.into();
        self
    }

    pub fn contents(&self) -> &UiWidgetGroup {
        &self.contents
    }

    pub fn contents_mut(&mut self) -> &mut UiWidgetGroup {
        &mut self.contents
    }
}
