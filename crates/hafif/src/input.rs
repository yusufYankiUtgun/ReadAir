//! Olay denetleyicileri: tıklama, sürükleme, hareket, kaydırma, tuş, odak, uzun basış, kıstırma,
//! sürükle-bırak kaynağı ve hedefi.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::gdk::{ContentProvider, DragAction, Key, ModifierType};
use crate::glib::{Propagation, Signal, SourceId, Type, Value};
use crate::widget::{Press, ScrollEvent, WeakRef, Widget};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PropagationPhase {
    Capture,
    #[default]
    Bubble,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventSequenceState {
    Claimed,
    Denied,
}

#[derive(Default)]
pub struct Base {
    widget: RefCell<WeakRef<Widget>>,
    phase: Cell<PropagationPhase>,
    /// 0: her düğme.
    button: Cell<u32>,
    cur_button: Cell<u32>,
    state: Cell<u32>,
    claimed: Cell<bool>,
    /// Sıralı basış sürerken `true`.
    live: Cell<bool>,
}

macro_rules! ctrl {
    ($name:ident, $data:ident, $var:ident) => {
        #[derive(Clone)]
        pub struct $name(pub(crate) Rc<$data>);
        impl From<$name> for Ctrl {
            fn from(c: $name) -> Ctrl {
                Ctrl::$var(c)
            }
        }
        #[allow(dead_code)]
        impl $name {
            pub fn new() -> Self {
                $name(Rc::new($data::default()))
            }
            pub fn builder() -> CtrlBuilder<$name> {
                CtrlBuilder($name::new())
            }
            pub fn widget(&self) -> Option<Widget> {
                self.0.base.widget.borrow().upgrade()
            }
            pub fn set_propagation_phase(&self, p: PropagationPhase) {
                self.0.base.phase.set(p);
            }
            pub fn current_event_state(&self) -> ModifierType {
                ModifierType(self.0.base.state.get())
            }
            pub fn set_button(&self, b: u32) {
                self.0.base.button.set(b);
            }
            pub fn current_button(&self) -> u32 {
                self.0.base.cur_button.get()
            }
            pub fn set_state(&self, s: EventSequenceState) -> bool {
                self.0.base.claimed.set(s == EventSequenceState::Claimed);
                true
            }
            fn base(&self) -> &Base {
                &self.0.base
            }
        }
        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }
    };
}
pub struct CtrlBuilder<T>(T);
macro_rules! ctrl_builder {
    ($($name:ident),*) => { $(
        impl CtrlBuilder<$name> {
            pub fn button(self, b: u32) -> Self {
                self.0.set_button(b);
                self
            }
            pub fn propagation_phase(self, p: PropagationPhase) -> Self {
                self.0.set_propagation_phase(p);
                self
            }
            pub fn build(self) -> $name {
                self.0
            }
        }
    )* };
}
ctrl_builder!(GestureClick, GestureDrag, DragSource);

type PressFn<T> = dyn Fn(&T, i32, f64, f64);
type PointFn<T> = dyn Fn(&T, f64, f64);
type VoidFn<T> = dyn Fn(&T);

#[derive(Default)]
pub struct ClickData {
    base: Base,
    pressed: Signal<PressFn<GestureClick>>,
    released: Signal<PressFn<GestureClick>>,
}
#[derive(Default)]
pub struct DragData {
    base: Base,
    begin: Signal<PointFn<GestureDrag>>,
    update: Signal<PointFn<GestureDrag>>,
    end: Signal<PointFn<GestureDrag>>,
    start: Cell<(f64, f64)>,
    last: Cell<(f64, f64)>,
}
#[derive(Default)]
pub struct LongData {
    base: Base,
    pressed: Signal<PointFn<GestureLongPress>>,
    timer: RefCell<Option<SourceId>>,
    at: Cell<(f64, f64)>,
}
#[derive(Default)]
pub struct ZoomData {
    base: Base,
    begin: Signal<dyn Fn(&GestureZoom, Option<()>)>,
    scale: Signal<dyn Fn(&GestureZoom, f64)>,
    center: Cell<Option<(f64, f64)>>,
}
#[derive(Default)]
pub struct MotionData {
    base: Base,
    enter: Signal<PointFn<EventControllerMotion>>,
    motion: Signal<PointFn<EventControllerMotion>>,
    leave: Signal<VoidFn<EventControllerMotion>>,
}
#[derive(Default)]
pub struct FocusData {
    base: Base,
    enter: Signal<VoidFn<EventControllerFocus>>,
    leave: Signal<VoidFn<EventControllerFocus>>,
}
type KeyFn = dyn Fn(&EventControllerKey, Key, u32, ModifierType) -> Propagation;
#[derive(Default)]
pub struct KeyData {
    base: Base,
    pressed: Signal<KeyFn>,
}
type ScrollFn = dyn Fn(&EventControllerScroll, f64, f64) -> Propagation;
#[derive(Default)]
pub struct ScrollData {
    base: Base,
    scroll: Signal<ScrollFn>,
    begin: Signal<VoidFn<EventControllerScroll>>,
    end: Signal<VoidFn<EventControllerScroll>>,
    smooth: Cell<bool>,
    active: Cell<bool>,
}
type PrepareFn = dyn Fn(&DragSource, f64, f64) -> Option<ContentProvider>;
#[derive(Default)]
pub struct SourceData {
    base: Base,
    prepare: Signal<PrepareFn>,
    begin: Signal<dyn Fn(&DragSource, &Drag)>,
    end: Signal<dyn Fn(&DragSource, &Drag, bool)>,
    pub(crate) icon: RefCell<Option<(WeakRef<Widget>, i32, i32)>>,
    start: Cell<(f64, f64)>,
    pub(crate) actions: Cell<u32>,
}
/// Sürmekte olan sürükleme işlemi.
pub struct Drag;
type DropMotionFn = dyn Fn(&DropTarget, f64, f64) -> DragAction;
type DropFn = dyn Fn(&DropTarget, &Value, f64, f64) -> bool;
#[derive(Default)]
pub struct TargetData {
    base: Base,
    types: RefCell<Vec<Type>>,
    value: RefCell<Option<Value>>,
    enter: Signal<DropMotionFn>,
    motion: Signal<DropMotionFn>,
    leave: Signal<VoidFn<DropTarget>>,
    drop: Signal<DropFn>,
    actions: Cell<u32>,
}

ctrl!(GestureClick, ClickData, Click);
ctrl!(GestureDrag, DragData, Drag);
ctrl!(GestureLongPress, LongData, Long);
ctrl!(GestureZoom, ZoomData, Zoom);
ctrl!(EventControllerMotion, MotionData, Motion);
ctrl!(EventControllerFocus, FocusData, Focus);
ctrl!(EventControllerKey, KeyData, Key);
ctrl!(EventControllerScroll, ScrollData, Scroll);
ctrl!(DragSource, SourceData, Source);
ctrl!(DropTarget, TargetData, Target);

#[derive(Clone)]
pub enum Ctrl {
    Click(GestureClick),
    Drag(GestureDrag),
    Long(GestureLongPress),
    Zoom(GestureZoom),
    Motion(EventControllerMotion),
    Focus(EventControllerFocus),
    Key(EventControllerKey),
    Scroll(EventControllerScroll),
    Source(DragSource),
    Target(DropTarget),
}

macro_rules! connect {
    ($t:ident { $($f:ident => $sig:ident ( $($a:ty),* ) $(-> $r:ty)?;)* }) => {
        impl $t { $(
            pub fn $f<F: Fn(&$t $(, $a)*) $(-> $r)? + 'static>(&self, f: F) {
                self.0.$sig.add(Rc::new(f));
            }
        )* }
    };
}
connect!(GestureClick { connect_pressed => pressed(i32, f64, f64); connect_released => released(i32, f64, f64); });
connect!(GestureDrag { connect_drag_begin => begin(f64, f64); connect_drag_update => update(f64, f64); connect_drag_end => end(f64, f64); });
connect!(GestureLongPress { connect_pressed => pressed(f64, f64); });
connect!(GestureZoom { connect_begin => begin(Option<()>); connect_scale_changed => scale(f64); });
connect!(EventControllerMotion { connect_enter => enter(f64, f64); connect_motion => motion(f64, f64); connect_leave => leave(); });
connect!(EventControllerFocus { connect_enter => enter(); connect_leave => leave(); });
connect!(EventControllerKey { connect_key_pressed => pressed(Key, u32, ModifierType) -> Propagation; });
connect!(EventControllerScroll { connect_scroll => scroll(f64, f64) -> Propagation; connect_scroll_begin => begin(); connect_scroll_end => end(); });
connect!(DragSource { connect_prepare => prepare(f64, f64) -> Option<ContentProvider>; connect_drag_begin => begin(&Drag); connect_drag_end => end(&Drag, bool); });
connect!(DropTarget { connect_enter => enter(f64, f64) -> DragAction; connect_motion => motion(f64, f64) -> DragAction; connect_leave => leave(); connect_drop => drop(&Value, f64, f64) -> bool; });

impl GestureDrag {
    pub fn start_point(&self) -> Option<(f64, f64)> {
        self.0.base.live.get().then(|| self.0.start.get())
    }
}
impl GestureZoom {
    pub fn bounding_box_center(&self) -> Option<(f64, f64)> {
        self.0.center.get()
    }
}
impl EventControllerScroll {
    /// Dokunmatik yüzeyden gelen sürekli kaydırma mı (tekerlek çentiği değil)?
    pub fn is_smooth(&self) -> bool {
        self.0.smooth.get()
    }
}
impl CtrlBuilder<DragSource> {
    pub fn actions(self, a: DragAction) -> Self {
        self.0 .0.actions.set(a.0);
        self
    }
}
impl DragSource {
    pub fn set_icon(&self, p: Option<&crate::WidgetPaintable>, x: i32, y: i32) {
        *self.0.icon.borrow_mut() = p.map(|p| (p.0.clone(), x, y));
    }
    pub(crate) fn emit_begin(&self) {
        for f in self.0.begin.list() {
            f(self, &Drag);
        }
    }
    pub(crate) fn emit_end(&self) {
        for f in self.0.end.list() {
            f(self, &Drag, false);
        }
    }
}
impl GestureDrag {
    /// İmlecin widget'a göre son yeri.
    pub fn position(&self) -> (f64, f64) {
        self.0.last.get()
    }
}
impl DropTarget {
    pub fn with(t: Type, a: DragAction) -> Self {
        let d = DropTarget::new();
        *d.0.types.borrow_mut() = vec![t];
        d.0.actions.set(a.0);
        d
    }
    pub fn set_types(&self, t: &[Type]) {
        *self.0.types.borrow_mut() = t.to_vec();
    }
    /// Değer sürükleme başlar başlamaz bilindiğinden etkisizdir.
    pub fn set_preload(&self, _on: bool) {}
    pub fn value(&self) -> Option<Value> {
        self.0.value.borrow().clone()
    }
    pub(crate) fn accepts(&self, v: &Value) -> bool {
        let t = match v {
            Value::Str(_) => Type::STRING,
            Value::Files(_) => Type::FILES,
        };
        self.0.types.borrow().contains(&t)
    }
    pub(crate) fn emit_motion(&self, enter: bool, v: &Value, x: f64, y: f64) -> DragAction {
        *self.0.value.borrow_mut() = Some(v.clone());
        let l = if enter { self.0.enter.list() } else { self.0.motion.list() };
        let mut a = None;
        for f in l {
            a = Some(f(self, x, y));
        }
        a.unwrap_or(if self.0.actions.get() & DragAction::COPY.0 != 0 { DragAction::COPY } else { DragAction(self.0.actions.get()) })
    }
    pub(crate) fn emit_leave(&self) {
        *self.0.value.borrow_mut() = None;
        for f in self.0.leave.list() {
            f(self);
        }
    }
    pub(crate) fn emit_drop(&self, v: &Value, x: f64, y: f64) -> bool {
        let mut ok = false;
        for f in self.0.drop.list() {
            ok |= f(self, v, x, y);
        }
        *self.0.value.borrow_mut() = None;
        ok
    }
}

/// Sürükleme başlatma eşiği (px).
pub(crate) const DRAG_THRESHOLD: f64 = 8.0;

impl Ctrl {
    fn base(&self) -> &Base {
        match self {
            Ctrl::Click(c) => c.base(),
            Ctrl::Drag(c) => c.base(),
            Ctrl::Long(c) => c.base(),
            Ctrl::Zoom(c) => c.base(),
            Ctrl::Motion(c) => c.base(),
            Ctrl::Focus(c) => c.base(),
            Ctrl::Key(c) => c.base(),
            Ctrl::Scroll(c) => c.base(),
            Ctrl::Source(c) => c.base(),
            Ctrl::Target(c) => c.base(),
        }
    }
    pub(crate) fn set_widget(&self, w: &Widget) {
        *self.base().widget.borrow_mut() = WeakRef::new(w);
    }
    pub(crate) fn phase(&self) -> PropagationPhase {
        self.base().phase.get()
    }
    pub(crate) fn take_claim(&self) -> bool {
        self.base().claimed.replace(false)
    }
    /// Basışı izlemeye değer mi?
    pub(crate) fn wants_press(&self, button: u32) -> bool {
        match self {
            Ctrl::Click(c) => c.0.base.button.get() == 0 || c.0.base.button.get() == button,
            Ctrl::Drag(c) => c.0.base.button.get() == button || (c.0.base.button.get() == 0 && button == 1),
            Ctrl::Long(_) | Ctrl::Source(_) => button == 1,
            _ => false,
        }
    }
    pub(crate) fn press(&self, e: &Press) {
        let b = self.base();
        b.live.set(true);
        b.claimed.set(false);
        b.cur_button.set(e.button);
        b.state.set(e.state);
        match self {
            Ctrl::Click(c) => {
                for f in c.0.pressed.list() {
                    f(c, e.n, e.x, e.y);
                }
            }
            Ctrl::Drag(c) => {
                c.0.start.set((e.x, e.y));
                c.0.last.set((0.0, 0.0));
                for f in c.0.begin.list() {
                    f(c, e.x, e.y);
                }
            }
            Ctrl::Long(c) => {
                c.0.at.set((e.x, e.y));
                let w = Rc::downgrade(&c.0);
                let t = crate::glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                    if let Some(d) = w.upgrade() {
                        d.timer.borrow_mut().take();
                        let c = GestureLongPress(d);
                        let (x, y) = c.0.at.get();
                        for f in c.0.pressed.list() {
                            f(&c, x, y);
                        }
                        // Uzun basış ardından gelen tıklamayı iptal eder.
                        if let Some(s) = c.widget().and_then(|w| w.surface()) {
                            s.claim_press(&Ctrl::Long(c));
                        }
                    }
                });
                if let Some(o) = c.0.timer.borrow_mut().replace(t) {
                    o.remove();
                }
            }
            Ctrl::Source(c) => c.0.start.set((e.x, e.y)),
            _ => {}
        }
    }
    /// Sürükleme kaynağı eşiği aştıysa içeriği döndürür.
    pub(crate) fn moved(&self, x: f64, y: f64) -> Option<(DragSource, ContentProvider)> {
        if !self.base().live.get() {
            return None;
        }
        match self {
            Ctrl::Drag(c) => {
                let s = c.0.start.get();
                let d = (x - s.0, y - s.1);
                if d != c.0.last.replace(d) {
                    for f in c.0.update.list() {
                        f(c, d.0, d.1);
                    }
                }
            }
            Ctrl::Long(c) => {
                let s = c.0.at.get();
                if (x - s.0).hypot(y - s.1) > DRAG_THRESHOLD {
                    self.cancel();
                }
            }
            Ctrl::Source(c) => {
                let s = c.0.start.get();
                if (x - s.0).hypot(y - s.1) > DRAG_THRESHOLD {
                    self.base().live.set(false);
                    let p = c.0.prepare.list().iter().find_map(|f| f(c, s.0, s.1));
                    return p.map(|p| (c.clone(), p));
                }
            }
            _ => {}
        }
        None
    }
    pub(crate) fn release(&self, e: &Press) {
        let b = self.base();
        if !b.live.replace(false) {
            return;
        }
        b.state.set(e.state);
        match self {
            Ctrl::Click(c) => {
                for f in c.0.released.list() {
                    f(c, e.n, e.x, e.y);
                }
            }
            Ctrl::Drag(c) => {
                let s = c.0.start.get();
                for f in c.0.end.list() {
                    f(c, e.x - s.0, e.y - s.1);
                }
            }
            Ctrl::Long(c) => {
                if let Some(t) = c.0.timer.borrow_mut().take() {
                    t.remove();
                }
            }
            _ => {}
        }
    }
    pub(crate) fn cancel(&self) {
        if !self.base().live.replace(false) {
            return;
        }
        match self {
            Ctrl::Drag(c) => {
                let d = c.0.last.get();
                for f in c.0.end.list() {
                    f(c, d.0, d.1);
                }
            }
            Ctrl::Long(c) => {
                if let Some(t) = c.0.timer.borrow_mut().take() {
                    t.remove();
                }
            }
            _ => {}
        }
    }
    pub(crate) fn same(&self, o: &Ctrl) -> bool {
        std::ptr::eq(self.base(), o.base())
    }
    pub(crate) fn crossing(&self, enter: bool, x: f64, y: f64) {
        if let Ctrl::Motion(c) = self {
            if enter {
                for f in c.0.enter.list() {
                    f(c, x, y);
                }
            } else {
                for f in c.0.leave.list() {
                    f(c);
                }
            }
        }
    }
    pub(crate) fn pointer(&self, x: f64, y: f64, state: u32) {
        if let Ctrl::Motion(c) = self {
            c.0.base.state.set(state);
            for f in c.0.motion.list() {
                f(c, x, y);
            }
        }
    }
    pub(crate) fn focus(&self, on: bool) {
        if let Ctrl::Focus(c) = self {
            for f in if on { c.0.enter.list() } else { c.0.leave.list() } {
                f(c);
            }
        }
    }
    pub(crate) fn key(&self, sym: u32, code: u32, state: u32) -> bool {
        if let Ctrl::Key(c) = self {
            c.0.base.state.set(state);
            return c.0.pressed.list().iter().any(|f| f(c, Key(sym), code, ModifierType(state)) == Propagation::Stop);
        }
        false
    }
    pub(crate) fn scroll(&self, e: &ScrollEvent) -> bool {
        if let Ctrl::Scroll(c) = self {
            c.0.base.state.set(e.state);
            c.0.smooth.set(e.smooth);
            if e.stop {
                if c.0.active.replace(false) {
                    for f in c.0.end.list() {
                        f(c);
                    }
                }
                return false;
            }
            if e.smooth && !c.0.active.replace(true) {
                for f in c.0.begin.list() {
                    f(c);
                }
            }
            return c.0.scroll.list().iter().any(|f| f(c, e.dx, e.dy) == Propagation::Stop);
        }
        false
    }
    pub(crate) fn pinch(&self, begin: bool, scale: f64, x: f64, y: f64) -> bool {
        if let Ctrl::Zoom(c) = self {
            c.0.center.set(Some((x, y)));
            if begin {
                for f in c.0.begin.list() {
                    f(c, None);
                }
            } else {
                for f in c.0.scale.list() {
                    f(c, scale);
                }
            }
            return true;
        }
        false
    }
}
