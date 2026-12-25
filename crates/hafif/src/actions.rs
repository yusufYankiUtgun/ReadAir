//! Eylem adı taşıyan widget'ların (düğme, menü düğmesi) eyleme bağlanması.

use std::cell::RefCell;
use std::rc::Rc;

use crate::glib::Variant;
use crate::widget::{ActionLink, Widget};

pub(crate) fn set_name(w: &Widget, name: Option<&str>) {
    let t = w.0.action.borrow().as_ref().and_then(|a| a.target.clone());
    let link = name.map(|n| {
        let (n, t2) = crate::glib::parse_detailed(n);
        ActionLink { name: n, target: t2.or(t), bound: RefCell::new(None) }
    });
    let old = std::mem::replace(&mut *w.0.action.borrow_mut(), link);
    drop(old);
    relink(w);
}
pub(crate) fn set_target(w: &Widget, t: Option<&Variant>) {
    let old = w.0.action.borrow_mut().take();
    let l = ActionLink { name: old.as_ref().map(|o| o.name.clone()).unwrap_or_default(), target: t.cloned(), bound: RefCell::new(None) };
    drop(old);
    *w.0.action.borrow_mut() = Some(l);
    relink(w);
}
fn sync(w: &Widget) {
    let r = {
        let a = w.0.action.borrow();
        let Some(a) = a.as_ref() else { return };
        let b = a.bound.borrow();
        match b.as_ref() {
            Some((act, _)) => (act.is_enabled(), act.checked(a.target.as_ref())),
            None => (false, None),
        }
    };
    w.set_sensitive(r.0);
    if let Some(on) = r.1 {
        w.imp().set_bool(w, "action-state", on);
    }
}
/// Ağaç pencereye bağlandıkça alt ağaçtaki eylem bağları yeniden çözülür.
pub(crate) fn relink(w: &Widget) {
    if w.root().is_none() {
        return;
    }
    let name = w.0.action.borrow().as_ref().map(|a| a.name.clone()).filter(|n| !n.is_empty());
    if let Some(n) = name {
        let act = w.find_action(&n);
        let old = w.0.action.borrow().as_ref().and_then(|a| a.bound.borrow_mut().take());
        if let Some((a, id)) = old {
            a.off_notify(&id);
        }
        if let Some(act) = act {
            let ww = w.weak();
            let id = act.on_notify(Rc::new(move || {
                if let Some(w) = ww.upgrade() {
                    sync(&w);
                }
            }));
            if let Some(a) = w.0.action.borrow().as_ref() {
                *a.bound.borrow_mut() = Some((act, id));
            }
        }
        sync(w);
    }
    for k in w.kids() {
        relink(&k);
    }
}
type Bound = (crate::gio::SimpleAction, Option<Variant>);
pub(crate) fn bound(w: &Widget) -> Option<Bound> {
    w.0.action.borrow().as_ref().and_then(|a| Some((a.bound.borrow().as_ref()?.0.clone(), a.target.clone())))
}
/// Widget'ın eylemini çalıştırır; eylemi yoksa `false`.
pub(crate) fn fire(w: &Widget) -> bool {
    run(bound(w))
}
pub(crate) fn run(a: Option<Bound>) -> bool {
    match a {
        Some((act, t)) => {
            let t = if act.takes_param() || act.state().is_some_and(|s| !matches!(s, Variant::Bool(_))) { t } else { None };
            act.activate(t.as_ref());
            true
        }
        None => false,
    }
}
