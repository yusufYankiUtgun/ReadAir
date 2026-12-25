//! `Tür::builder()` zinciri: ortak widget özellikleri burada, türe özgü olanlar kendi modülünde.

use crate::glib::Variant;
use crate::widget::{Align, Class, Overflow};

pub struct Builder<T>(pub(crate) T);
impl<T: Class> Builder<T> {
    fn w(&self) -> &crate::Widget {
        self.0.as_ref()
    }
    pub fn build(self) -> T {
        self.0
    }
    pub fn halign(self, a: Align) -> Self {
        self.w().set_halign(a);
        self
    }
    pub fn valign(self, a: Align) -> Self {
        self.w().set_valign(a);
        self
    }
    pub fn hexpand(self, e: bool) -> Self {
        self.w().set_hexpand(e);
        self
    }
    pub fn vexpand(self, e: bool) -> Self {
        self.w().set_vexpand(e);
        self
    }
    pub fn margin_top(self, v: i32) -> Self {
        self.w().set_margin_top(v);
        self
    }
    pub fn margin_bottom(self, v: i32) -> Self {
        self.w().set_margin_bottom(v);
        self
    }
    pub fn margin_start(self, v: i32) -> Self {
        self.w().set_margin_start(v);
        self
    }
    pub fn margin_end(self, v: i32) -> Self {
        self.w().set_margin_end(v);
        self
    }
    pub fn width_request(self, v: i32) -> Self {
        self.w().set_width_request(v);
        self
    }
    pub fn height_request(self, v: i32) -> Self {
        self.w().set_height_request(v);
        self
    }
    pub fn visible(self, v: bool) -> Self {
        self.w().set_visible(v);
        self
    }
    pub fn sensitive(self, v: bool) -> Self {
        self.w().set_sensitive(v);
        self
    }
    pub fn can_target(self, v: bool) -> Self {
        self.w().set_can_target(v);
        self
    }
    pub fn focusable(self, v: bool) -> Self {
        self.w().set_focusable(v);
        self
    }
    pub fn focus_on_click(self, v: bool) -> Self {
        self.w().set_focus_on_click(v);
        self
    }
    pub fn overflow(self, v: Overflow) -> Self {
        self.w().set_overflow(v);
        self
    }
    pub fn tooltip_text(self, t: impl Into<String>) -> Self {
        self.w().set_tooltip_text(Some(&t.into()));
        self
    }
    pub fn css_classes(self, v: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        for c in v {
            self.w().add_css_class(c.as_ref());
        }
        self
    }
    pub fn action_name(self, n: &str) -> Self {
        crate::actions::set_name(self.w(), Some(n));
        self
    }
    pub fn action_target(self, v: &Variant) -> Self {
        crate::actions::set_target(self.w(), Some(v));
        self
    }
}

/// `Rc`'li geri çağrı bağlayan metotları yazar.
#[macro_export]
#[doc(hidden)]
macro_rules! connect_signal {
    ($t:ident { $($f:ident => $sig:ident ( $($a:ty),* ) $(-> $r:ty)?;)* }) => {
        impl $t { $(
            pub fn $f<F: Fn(&$t $(, $a)*) $(-> $r)? + 'static>(&self, f: F) {
                self.d().$sig.add(std::rc::Rc::new(f));
            }
        )* }
    };
}
/// Özellik değişimi: `connect_x_notify`.
#[macro_export]
#[doc(hidden)]
macro_rules! connect_notify {
    ($t:ident { $($f:ident => $n:literal;)* }) => {
        impl $t { $(
            pub fn $f<F: Fn(&$t) + 'static>(&self, f: F) {
                let w = self.downgrade();
                AsRef::<$crate::Widget>::as_ref(self).on_notify($n, std::rc::Rc::new(move || {
                    if let Some(w) = w.upgrade() {
                        f(&w);
                    }
                }));
            }
        )* }
    };
}
