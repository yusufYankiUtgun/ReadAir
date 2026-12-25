//! İpuçları: işaretçi 500 ms durunca küçük bir pencere.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use crate::glib::{self, SourceId};
use crate::surface::{Kind, Surface};
use crate::widget::{Orientation, Tooltip, WeakRef, Widget};

#[derive(Default)]
struct State {
    timer: RefCell<Option<SourceId>>,
    shown: RefCell<Option<(Rc<Surface>, String)>>,
    owner: RefCell<WeakRef<Widget>>,
    /// Az önce kapandıysa sonraki ipucu hemen açılır.
    warm: Cell<bool>,
}
thread_local! {
    static T: State = State::default();
}

pub fn hide() {
    let _ = T.try_with(|t| {
        if let Some(i) = t.timer.borrow_mut().take() {
            i.remove();
        }
        *t.owner.borrow_mut() = WeakRef::default();
        let s = t.shown.borrow_mut().take();
        if let Some((s, _)) = s {
            s.destroy();
        }
    });
}
/// Metni olan en yakın ata ve metni.
fn find(w: &Widget, px: f64, py: f64) -> Option<(Widget, String)> {
    let mut w = Some(w.clone());
    while let Some(x) = w {
        if !x.0.query_tooltip.is_empty() {
            let t = Tooltip::default();
            let o = x.origin();
            if x.0.query_tooltip.list().iter().any(|f| f(&x, (px - o.0) as i32, (py - o.1) as i32, false, &t)) {
                return Some((x.clone(), t.0.borrow().clone()));
            }
        }
        if let Some(t) = x.tooltip_text() {
            return Some((x, t));
        }
        w = x.parent();
    }
    None
}
/// İşaretçi hareket etti ya da altındaki widget değişti.
pub fn hover(s: &Rc<Surface>, w: Option<&Widget>) {
    if s.kind == Kind::Passive {
        return;
    }
    let (px, py) = s.pointer.get();
    let hit = w.and_then(|w| find(w, px, py));
    let Some((o, text)) = hit else {
        let had = T.with(|t| t.shown.borrow().is_some());
        hide();
        if had {
            T.with(|t| t.warm.set(true));
            glib::timeout_add_local_once(Duration::from_millis(500), || T.with(|t| t.warm.set(false)));
        }
        return;
    };
    let same = T.with(|t| t.owner.borrow().upgrade().as_ref() == Some(&o));
    let shown = T.with(|t| t.shown.borrow().as_ref().map(|s| s.1.clone()));
    if same && (shown.is_none() || shown.as_deref() == Some(&text)) {
        return;
    }
    let quick = shown.is_some() || T.with(|t| t.warm.get());
    hide();
    T.with(|t| {
        *t.owner.borrow_mut() = WeakRef::new(&o);
        let ws = Rc::downgrade(s);
        let id = glib::timeout_add_local_once(Duration::from_millis(if quick { 60 } else { 500 }), move || {
            T.with(|t| t.timer.borrow_mut().take());
            if let Some(s) = ws.upgrade() {
                show(&s);
            }
        });
        *t.timer.borrow_mut() = Some(id);
    });
}
/// Açık ipucunun metni değişti.
pub fn refresh(w: &Widget) {
    let mine = T.try_with(|t| t.shown.borrow().is_some() && t.owner.borrow().upgrade().as_ref() == Some(w)).unwrap_or(false);
    if mine {
        hide();
    }
}
fn show(s: &Rc<Surface>) {
    let Some(o) = T.with(|t| t.owner.borrow().upgrade()) else { return };
    let (px, py) = s.pointer.get();
    let Some((_, text)) = find(&o, px, py).filter(|t| !t.1.is_empty()) else { return };
    if !o.is_mapped() || !s.is_mapped() {
        return;
    }
    let tip = Widget::part("tooltip");
    let l = crate::Label::new(Some(&text));
    l.set_wrap(true);
    l.set_max_width_chars(50);
    tip.add(&l);
    let w = tip.measure(Orientation::Horizontal, -1).1;
    let h = tip.measure(Orientation::Vertical, w).1;
    let k = crate::settings::scale();
    let p = crate::x11::x().root_pos(s.win);
    // GTK gibi: widget'ın altına ortalı; büyük widget'ta işaretçinin altına.
    let r = o.abs_rect();
    let (mut x, mut y);
    if r.h > 80.0 || r.w > 300.0 {
        x = p.0 + (px as i32 - w / 2) * k;
        y = p.1 + (py as i32 + 24) * k;
    } else {
        x = p.0 + (r.x as i32 + r.w as i32 / 2 - w / 2) * k;
        y = p.1 + (r.b() as i32 + 6) * k;
    }
    let m = crate::popover::monitor_at(p.0 + px as i32 * k, p.1 + py as i32 * k);
    x = x.clamp(m.0, (m.0 + m.2 - w * k).max(m.0));
    if y + h * k > m.1 + m.3 {
        y = p.1 + (if r.h > 80.0 { py as i32 - 8 } else { r.y as i32 - 6 }) * k - h * k;
    }
    let sf = Surface::new(&tip, Kind::Passive, w, h, [0; 4]);
    sf.move_to(x, y);
    sf.map();
    T.with(|t| *t.shown.borrow_mut() = Some((sf, text)));
}
/// Test: görünen ipucu metni.
pub fn current() -> Option<String> {
    T.with(|t| t.shown.borrow().as_ref().map(|s| s.1.clone()))
}
