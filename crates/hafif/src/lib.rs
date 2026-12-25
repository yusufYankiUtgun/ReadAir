//! `hafif`: ReadAir'in arayüz katmanı. GTK 4 + libadwaita'nın bu uygulamada kullanılan bölümünü
//! aynı adlarla, doğrudan X11 üzerinde ve birkaç MB bellekle sunar.
#![allow(clippy::new_without_default)]

mod actions;
pub mod adw;
mod app;
mod builder;
mod colors;
mod controls;
mod css;
pub mod dialog;
mod entry;
pub mod gdk;
mod gfx;
pub mod gio;
pub mod glib;
mod icons;
mod input;
mod keys;
mod label;
mod layout;
mod list;
mod paint;
mod popover;
mod scroll;
mod settings;
pub mod shortcuts;
mod surface;
mod tabs;
mod text;
mod tooltip;
pub mod widget;
mod window;
mod x11;

pub use app::Application;
pub use builder::Builder;
pub use controls::*;
pub use dialog::{FileDialog, FileFilter, Helper, License};
pub use entry::{Entry, InputPurpose, PasswordEntry, SearchBar, SearchEntry};
pub use gfx::{Rle, Texture, Tint};
pub use input::{
    Ctrl, DragSource, DropTarget, EventControllerFocus, EventControllerKey, EventControllerMotion, EventControllerScroll, EventSequenceState, GestureClick,
    GestureDrag, GestureLongPress, GestureZoom, PropagationPhase,
};
pub use label::{Justification, Label};
pub use layout::{Box, Clamp, Grid, Overlay, Revealer, RevealerTransitionType, Stack, StackTransitionType};
pub use list::{FlowBox, FlowBoxChild, ListBox, ListBoxRow, ListView, SelectionMode};
pub use paint::Painter as Snapshot;
pub use popover::{ArrowType, MenuButton, Popover, PopoverMenu};
pub use scroll::{Adjustment, PolicyType, ScrolledWindow};
pub use settings::Settings;
pub use text::{Ellipsize, Wrap};
pub use widget::{
    bin_measure, Align, Cast, CastNone, Class, FrameClock, Imp, IsA, KeyEvent, Orientation, Overflow, PickFlags, Press, ScrollEvent, TickCallbackId, WeakRef, Widget,
};
pub use window::{ApplicationWindow, Window};

pub mod prelude {
    pub use crate::glib::{FromVariant, ToValue, ToVariant};
    pub use crate::widget::{Cast, CastNone, Class, IsA};
}
pub mod pango {
    pub use crate::text::{Ellipsize as EllipsizeMode, Wrap as WrapMode};
}
pub mod graphene {
    pub use crate::gfx::{Point, Rect};
}
pub mod gsk {
    pub use crate::gfx::{FillRule, Path, PathBuilder, RoundedRect, ScalingFilter, Stroke};
}

pub const STYLE_PROVIDER_PRIORITY_APPLICATION: u32 = 600;

/// Çalışma sırasında değişebilen stil sayfası.
#[derive(Clone)]
pub struct CssProvider(std::rc::Rc<std::cell::Cell<u32>>);
impl CssProvider {
    pub fn new() -> Self {
        thread_local! { static NEXT: std::cell::Cell<u32> = const { std::cell::Cell::new(1) }; }
        CssProvider(std::rc::Rc::new(std::cell::Cell::new(NEXT.with(|n| n.replace(n.get() + 1)))))
    }
    pub fn load_from_string(&self, s: &str) {
        widget::provider(self.0.get(), None, Some(s));
    }
}
pub fn style_context_add_provider_for_display(_d: &gdk::Display, p: &CssProvider, prio: u32) {
    widget::provider(p.0.get(), Some(prio), None);
}

/// Widget'ın görüntüsü (sürükleme simgesi, ekran görüntüsü).
pub struct WidgetPaintable(pub(crate) WeakRef<Widget>);
impl WidgetPaintable {
    pub fn new(w: Option<&impl Class>) -> Self {
        WidgetPaintable(w.map(|w| WeakRef::new(w.as_ref())).unwrap_or_default())
    }
}
/// Bir widget'ı (gölgesiz) dokuya çizer; `scale` piksel katsayısı.
pub fn snapshot(w: &Widget, scale: i32) -> Texture {
    let a = w.alloc();
    surface::render_widget(w, gfx::IRect::new(a.0 * scale, a.1 * scale, (a.0 + a.2) * scale, (a.1 + a.3) * scale), scale)
}
pub(crate) struct DragIcon;
impl DragIcon {
    pub(crate) fn surface(w: &Widget) -> std::rc::Rc<surface::Surface> {
        let t = snapshot(w, settings::scale());
        let (ww, h) = (w.alloc().2.max(1), w.alloc().3.max(1));
        let p = Picture::new();
        p.set_paintable(Some(&t));
        let s = surface::Surface::new(&p, surface::Kind::Passive, ww, h, [0; 4]);
        s.map();
        s
    }
}

/// Bekleyen yerleşimleri hemen yapar.
pub fn settle() {
    surface::settle();
}
/// İçeriği birazdan gelecek pencerenin yarım karesini atlar; `release_frame` ya da `max` bitince çizilir.
pub fn hold_frame(w: &Widget, max: std::time::Duration) {
    surface::hold(w, max);
}
pub fn release_frame(w: &Widget) {
    surface::release(w);
}
/// `w`'nin içeriği aygıt pikseli olarak `(dx, dy)` kaydı; yeniden çizmek yerine ekrandaki görüntü
/// kaydırılır. `fixed`: widget'ın çizdiği, içerikle kaymayan parçalar (widget koordinatı).
pub fn shift_content(w: &Widget, dx: i32, dy: i32, fixed: &[gfx::Rect]) {
    surface::shift(w, dx, dy, fixed);
}
/// Görünen ipucu (test).
pub fn current_tooltip() -> Option<String> {
    tooltip::current()
}
/// Yığındaki boş sayfaları bir sonraki turda sisteme verir.
pub fn trim_soon() {
    surface::trim_soon();
}
