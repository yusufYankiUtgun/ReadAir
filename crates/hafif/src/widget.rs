//! Widget çekirdeği: ağaç, stil, ölçüm/yerleşim, çizim, durum ve eylem arama.

use std::any::Any;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Instant;

use crate::css::{st, BgImage, Clip, Element, LineStyle, Sheet, Style};
use crate::gfx::{Point, Rect, RoundedRect, RGBA};
use crate::gio::{SimpleAction, SimpleActionGroup};
use crate::glib::{ControlFlow, Signal, SignalHandlerId, Variant};
use crate::input::Ctrl;
use crate::paint::Painter;
use crate::surface::Surface;
use crate::text::Font;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Orientation {
    Horizontal,
    Vertical,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Align {
    #[default]
    Fill,
    Start,
    End,
    Center,
    Baseline,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Overflow {
    #[default]
    Visible,
    Hidden,
}

/// Widget sınıfının davranışı. Ölçüm ve yerleşim içerik kutusu içindir (kenarlık/dolgu hariç).
#[allow(unused_variables)]
pub trait Imp: Any {
    /// `Vertical` için `for_size` genişliktir (−1: serbest); `Horizontal` için hep −1.
    fn measure(&self, w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
        bin_measure(w, o, for_size)
    }
    fn allocate(&self, w: &Widget, width: i32, height: i32) {
        for k in w.kids() {
            k.allocate(0, 0, width, height);
        }
    }
    /// İçerik; koordinat başlangıcı içerik kutusunun sol üstüdür.
    fn draw(&self, w: &Widget, p: &mut Painter) {
        w.draw_kids(p);
    }
    /// Sol/orta/sağ tuş; `true`: olay burada tüketildi.
    fn press(&self, w: &Widget, e: &Press) -> bool {
        false
    }
    fn drag(&self, w: &Widget, x: f64, y: f64) {}
    fn release(&self, w: &Widget, e: &Press) {}
    /// Basış başka bir hareket tarafından devralındı.
    fn cancel(&self, w: &Widget) {}
    fn motion(&self, w: &Widget, x: f64, y: f64) {}
    fn leave(&self, w: &Widget) {}
    fn key(&self, w: &Widget, e: &KeyEvent) -> bool {
        false
    }
    fn scroll(&self, w: &Widget, e: &ScrollEvent) -> bool {
        false
    }
    fn focus_changed(&self, w: &Widget, on: bool) {}
    fn mapped(&self, w: &Widget, on: bool) {}
    fn state_changed(&self, w: &Widget) {}
    /// Tab sırası için çocuklar (varsayılan: ağaç sırası).
    fn style_changed(&self, w: &Widget) {}
    /// Yok edilirken döngüleri kıracak son temizlik.
    fn dispose(&self, w: &Widget) {}
    /// Kendi kaydıran içerik (belge görüntüleyici, sanal liste) ayarları alır ve `true` döner.
    fn set_adjustments(&self, w: &Widget, h: &crate::scroll::Adjustment, v: &crate::scroll::Adjustment) -> bool {
        false
    }
    fn get_bool(&self, w: &Widget, name: &str) -> Option<bool> {
        None
    }
    fn set_bool(&self, w: &Widget, name: &str, v: bool) {}
}
/// Çocuklarını üst üste, tüm alana yerleştiren varsayılan davranış.
pub struct Bin;
impl Imp for Bin {}

pub fn bin_measure(w: &Widget, o: Orientation, for_size: i32) -> (i32, i32) {
    let (mut m, mut n) = (0, 0);
    for k in w.kids() {
        let (a, b) = k.measure(o, for_size);
        m = m.max(a);
        n = n.max(b);
    }
    (m, n)
}

#[derive(Clone, Copy, Debug)]
pub struct Press {
    pub button: u32,
    pub n: i32,
    pub x: f64,
    pub y: f64,
    pub state: u32,
}
#[derive(Clone, Debug)]
pub struct KeyEvent {
    pub sym: u32,
    pub text: Option<char>,
    pub code: u32,
    pub state: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct ScrollEvent {
    pub dx: f64,
    pub dy: f64,
    /// Dokunmatik yüzey: kesirli değerler (1 birim: 15 libinput pikseli); tekerlek: tam çentik.
    pub smooth: bool,
    /// Dokunmatik hareket bitti (atalet başlar).
    pub stop: bool,
    pub state: u32,
}

/// (ölçüm yönü, verilen boyut, en küçük, doğal) — son ölçümler.
type MeasureCache = Vec<(Orientation, i32, i32, i32)>;

pub struct Node {
    chain: &'static [&'static str],
    tag: Cell<&'static str>,
    name: RefCell<String>,
    classes: RefCell<Vec<Box<str>>>,
    state: Cell<u32>,
    parent: RefCell<Weak<Node>>,
    kids: RefCell<Vec<Widget>>,
    imp: Box<dyn Imp>,
    data: Vec<Box<dyn Any>>,
    pub(crate) halign: Cell<Align>,
    pub(crate) valign: Cell<Align>,
    hexpand: Cell<Option<bool>>,
    vexpand: Cell<Option<bool>>,
    /// Üst, sağ, alt, sol.
    margin: Cell<[i32; 4]>,
    req: Cell<(i32, i32)>,
    visible: Cell<bool>,
    child_visible: Cell<bool>,
    can_target: Cell<bool>,
    can_focus: Cell<bool>,
    focusable: Cell<bool>,
    focus_on_click: Cell<bool>,
    overflow: Cell<Overflow>,
    opacity: Cell<f64>,
    /// Kenarlık kutusu, üstün içerik koordinatlarında.
    alloc: Cell<(i32, i32, i32, i32)>,
    cache: RefCell<MeasureCache>,
    needs_alloc: Cell<bool>,
    redraw: Cell<bool>,
    is_mapped: Cell<bool>,
    style: RefCell<Option<Rc<Style>>>,
    trans: RefCell<Option<(Rc<Style>, Instant, f32)>>,
    pub(crate) ctrls: RefCell<Vec<Ctrl>>,
    notify: RefCell<Vec<(u64, &'static str, Rc<dyn Fn()>)>>,
    groups: RefCell<Vec<(String, SimpleActionGroup)>>,
    /// Eyleme bağlı düğmenin temizlenmesi için.
    pub(crate) action: RefCell<Option<ActionLink>>,
    pub(crate) tooltip: RefCell<Option<String>>,
    pub(crate) tooltip_markup: Cell<bool>,
    pub(crate) query_tooltip: Signal<TooltipFn>,
    pub(crate) cursor: RefCell<Option<String>>,
    pub(crate) surface: RefCell<Weak<Surface>>,
    map: Signal<dyn Fn(&Widget)>,
    unmap: Signal<dyn Fn(&Widget)>,
    destroy: Signal<dyn Fn(&Widget)>,
    destroyed: Cell<bool>,
    extra: OnceCell<Box<dyn Any>>,
}
pub(crate) type TooltipFn = dyn Fn(&Widget, i32, i32, bool, &Tooltip) -> bool;
#[derive(Default)]
pub struct Tooltip(pub(crate) RefCell<String>);
impl Tooltip {
    pub fn set_text(&self, t: Option<&str>) {
        *self.0.borrow_mut() = t.unwrap_or("").to_string();
    }
}

pub struct ActionLink {
    pub name: String,
    pub target: Option<Variant>,
    pub bound: RefCell<Option<(SimpleAction, SignalHandlerId)>>,
}
impl Drop for ActionLink {
    fn drop(&mut self) {
        if let Some((a, id)) = self.bound.borrow_mut().take() {
            a.off_notify(&id);
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        for k in self.kids.get_mut().drain(..) {
            *k.0.parent.borrow_mut() = Weak::new();
        }
    }
}

#[derive(Clone)]
#[repr(transparent)]
pub struct Widget(pub(crate) Rc<Node>);
impl PartialEq for Widget {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}
impl Eq for Widget {}
impl Widget {
    /// Widget'ı ayırt eden adres (test).
    pub fn id(&self) -> *const () {
        Rc::as_ptr(&self.0) as *const ()
    }
}
impl std::fmt::Debug for Widget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.0.tag.get(), self.0.classes.borrow().join("."))
    }
}

/// Bütün widget türleri `Rc<Node>` üzerinde saydam sarmalayıcıdır.
///
/// # Safety
/// Uygulayan tür `#[repr(transparent)]` ile (dolaylı olarak) `Widget`'ı sarmalamalıdır.
pub unsafe trait Class: Clone + AsRef<Widget> + 'static {
    const NAME: &'static str;
    fn from_widget(w: Widget) -> Self;
}
unsafe impl Class for Widget {
    const NAME: &'static str = "Widget";
    fn from_widget(w: Widget) -> Self {
        w
    }
}
impl AsRef<Widget> for Widget {
    fn as_ref(&self) -> &Widget {
        self
    }
}
pub trait IsA<T: Class>: Class {}
impl IsA<Widget> for Widget {}

pub trait Cast: Class {
    fn upcast<T: Class>(self) -> T
    where
        Self: IsA<T>,
    {
        T::from_widget(self.as_ref().clone())
    }
    fn upcast_ref<T: Class>(&self) -> &T
    where
        Self: IsA<T>,
    {
        // Güvenli: `Class` sözleşmesi gereği T, Widget ile aynı düzendedir.
        unsafe { &*(self.as_ref() as *const Widget as *const T) }
    }
    fn is<T: Class>(&self) -> bool {
        self.as_ref().0.chain.contains(&T::NAME)
    }
    fn downcast<T: Class>(self) -> Result<T, Self> {
        if self.is::<T>() { Ok(T::from_widget(self.as_ref().clone())) } else { Err(self) }
    }
    fn downcast_ref<T: Class>(&self) -> Option<&T> {
        self.is::<T>().then(|| unsafe { &*(self.as_ref() as *const Widget as *const T) })
    }
}
impl<C: Class> Cast for C {}
pub trait CastNone {
    fn and_downcast<T: Class>(self) -> Option<T>;
}
impl<C: Class> CastNone for Option<C> {
    fn and_downcast<T: Class>(self) -> Option<T> {
        self.and_then(|c| c.downcast::<T>().ok())
    }
}

/// Widget türü tanımlar: `widget_class!(Button, "button", ButtonData, Widget)`; atalar yakından uzağa.
#[macro_export]
macro_rules! widget_class {
    ($name:ident, $data:ty, $parent:ty $(, $anc:ty)*) => {
        #[derive(Clone, PartialEq)]
        #[repr(transparent)]
        pub struct $name($parent);
        impl std::ops::Deref for $name {
            type Target = $parent;
            fn deref(&self) -> &$parent {
                &self.0
            }
        }
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                std::fmt::Debug::fmt(AsRef::<$crate::Widget>::as_ref(self), f)
            }
        }
        unsafe impl $crate::widget::Class for $name {
            const NAME: &'static str = stringify!($name);
            fn from_widget(w: $crate::Widget) -> Self {
                $name(<$parent as $crate::widget::Class>::from_widget(w))
            }
        }
        impl AsRef<$crate::Widget> for $name {
            fn as_ref(&self) -> &$crate::Widget {
                self.0.as_ref()
            }
        }
        impl $crate::widget::IsA<$name> for $name {}
        impl $crate::widget::IsA<$parent> for $name {}
        $(impl $crate::widget::IsA<$anc> for $name {})*
        impl From<$name> for $crate::Widget {
            fn from(w: $name) -> $crate::Widget {
                <$name as AsRef<$crate::Widget>>::as_ref(&w).clone()
            }
        }
        #[allow(dead_code)]
        impl $name {
            #[doc(hidden)]
            pub fn d(&self) -> &$data {
                <$name as AsRef<$crate::Widget>>::as_ref(self).data::<$data>()
            }
            pub fn downgrade(&self) -> $crate::WeakRef<$name> {
                $crate::WeakRef::new(self)
            }
        }
    };
}

pub struct WeakRef<T>(Weak<Node>, std::marker::PhantomData<T>);
impl<T> Clone for WeakRef<T> {
    fn clone(&self) -> Self {
        WeakRef(self.0.clone(), std::marker::PhantomData)
    }
}
impl<T> Default for WeakRef<T> {
    fn default() -> Self {
        WeakRef(Weak::new(), std::marker::PhantomData)
    }
}
impl<T: Class> WeakRef<T> {
    pub fn new(w: &T) -> Self {
        WeakRef(Rc::downgrade(&w.as_ref().0), std::marker::PhantomData)
    }
    pub fn upgrade(&self) -> Option<T> {
        self.0.upgrade().map(|n| T::from_widget(Widget(n)))
    }
}

// ---------------------------------------------------------------- ortak stil durumu

pub(crate) struct Theme {
    pub sheet: Sheet,
    pub font: Font,
    cache: HashMap<(usize, Vec<u32>), Rc<Style>>,
}
thread_local! {
    pub(crate) static THEME: RefCell<Theme> = RefCell::new(Theme {
        sheet: {
            let mut s = Sheet::default();
            s.add(include_str!("theme.css"), 200);
            s.add(&crate::colors::defs("Yaru-dark", true), 201);
            s
        },
        font: Font { family: Default::default(), size: 11.0 * 96.0 / 72.0, weight: 400, tnum: false },
        cache: HashMap::new(),
    });
}
/// Stil sayfası değişti: önbellek boşalır, bütün yüzeyler yeniden biçimlenir.
pub(crate) fn restyle_all() {
    THEME.with(|t| t.borrow_mut().cache.clear());
    for s in crate::surface::all() {
        let w = s.root();
        w.clear_style();
        w.queue_resize();
        s.damage_all();
    }
}
thread_local! {
    /// Uygulamanın stil sayfaları: (kimlik, öncelik, metin).
    static PROVIDERS: RefCell<Vec<(u32, Option<u32>, String)>> = const { RefCell::new(Vec::new()) };
}
/// Sağlayıcının önceliği ya da metni değişti; ikisi de belliyse kurallar uygulanır.
pub(crate) fn provider(id: u32, prio: Option<u32>, css: Option<&str>) {
    let ready = PROVIDERS.with(|v| {
        let mut v = v.borrow_mut();
        let i = v.iter().position(|p| p.0 == id).unwrap_or_else(|| {
            v.push((id, None, String::new()));
            v.len() - 1
        });
        let p = &mut v[i];
        p.1 = prio.or(p.1);
        if let Some(c) = css {
            if p.2 == c {
                return None;
            }
            p.2 = c.to_string();
        }
        p.1.map(|n| (n * 1000 + id, p.2.clone()))
    });
    let Some((prio, css)) = ready else { return };
    THEME.with(|t| {
        let mut t = t.borrow_mut();
        t.sheet.remove(prio);
        t.sheet.add(&css, prio);
    });
    restyle_all();
}
pub fn theme_color(name: &str) -> Option<RGBA> {
    THEME.with(|t| t.borrow().sheet.color(name))
}

impl Element for Widget {
    fn tag(&self) -> &str {
        self.0.tag.get()
    }
    fn has_class(&self, c: &str) -> bool {
        self.0.classes.borrow().iter().any(|x| **x == *c)
    }
    fn each_class(&self, f: &mut dyn FnMut(&str)) {
        for c in self.0.classes.borrow().iter() {
            f(c);
        }
    }
    fn id(&self) -> Option<String> {
        let n = self.0.name.borrow();
        (!n.is_empty()).then(|| n.clone())
    }
    fn states(&self) -> u32 {
        let mut s = self.0.state.get();
        if let Some(p) = self.parent() {
            let k = p.0.kids.borrow();
            if k.iter().find(|k| k.0.visible.get()) == Some(self) {
                s |= st::FIRST;
            }
            if k.iter().rev().find(|k| k.0.visible.get()) == Some(self) {
                s |= st::LAST;
            }
        }
        s
    }
    fn up(&self) -> Option<Self> {
        self.parent()
    }
}

// ---------------------------------------------------------------- Widget

impl Widget {
    pub fn create(chain: &'static [&'static str], tag: &'static str, imp: Box<dyn Imp>, data: Vec<Box<dyn Any>>) -> Widget {
        Widget(Rc::new(Node {
            chain,
            tag: Cell::new(tag),
            name: RefCell::new(String::new()),
            classes: RefCell::new(Vec::new()),
            state: Cell::new(0),
            parent: RefCell::new(Weak::new()),
            kids: RefCell::new(Vec::new()),
            imp,
            data,
            halign: Cell::new(Align::Fill),
            valign: Cell::new(Align::Fill),
            hexpand: Cell::new(None),
            vexpand: Cell::new(None),
            margin: Cell::new([0; 4]),
            req: Cell::new((-1, -1)),
            visible: Cell::new(true),
            child_visible: Cell::new(true),
            can_target: Cell::new(true),
            can_focus: Cell::new(true),
            focusable: Cell::new(false),
            focus_on_click: Cell::new(true),
            overflow: Cell::new(Overflow::Visible),
            opacity: Cell::new(1.0),
            alloc: Cell::new((0, 0, 0, 0)),
            cache: RefCell::new(Vec::new()),
            needs_alloc: Cell::new(true),
            redraw: Cell::new(true),
            is_mapped: Cell::new(false),
            style: RefCell::new(None),
            trans: RefCell::new(None),
            ctrls: RefCell::new(Vec::new()),
            notify: RefCell::new(Vec::new()),
            groups: RefCell::new(Vec::new()),
            action: RefCell::new(None),
            tooltip: RefCell::new(None),
            tooltip_markup: Cell::new(false),
            query_tooltip: Signal::default(),
            cursor: RefCell::new(None),
            surface: RefCell::new(Weak::new()),
            map: Signal::default(),
            unmap: Signal::default(),
            destroy: Signal::default(),
            destroyed: Cell::new(false),
            extra: OnceCell::new(),
        }))
    }
    /// Yalnız stil düğümü olan basit parça (iz, kaydırma başı, ok…).
    /// Stil sayfasında yalnız düğüm adıyla biçimlenen basit parça.
    pub fn part(tag: &'static str) -> Widget {
        Widget::create(&["Widget"], tag, Box::new(Bin), vec![])
    }
    pub(crate) fn part_with(tag: &'static str, imp: Box<dyn Imp>) -> Widget {
        Widget::create(&["Widget"], tag, imp, vec![])
    }
    pub fn downgrade(&self) -> WeakRef<Widget> {
        WeakRef::new(self)
    }
    pub(crate) fn weak(&self) -> WeakRef<Widget> {
        WeakRef::new(self)
    }
    #[doc(hidden)]
    pub fn data<T: 'static>(&self) -> &T {
        let n: &Node = &self.0;
        let i: &dyn Any = &*n.imp;
        if let Some(t) = i.downcast_ref::<T>() {
            return t;
        }
        n.data
            .iter()
            .find_map(|d| d.downcast_ref::<T>())
            .or_else(|| n.extra.get().and_then(|d| d.downcast_ref::<T>()))
            .unwrap_or_else(|| panic!("{} içinde {} yok", n.chain[0], std::any::type_name::<T>()))
    }
    pub(crate) fn try_data<T: 'static>(&self) -> Option<&T> {
        let n: &Node = &self.0;
        let i: &dyn Any = &*n.imp;
        i.downcast_ref::<T>().or_else(|| n.data.iter().find_map(|d| d.downcast_ref::<T>()))
    }
    /// Widget'a bir kez bağlanan ek veri (bileşen sarmalayıcılarının ömrünü widget'a bağlar).
    pub fn attach_data<T: 'static>(&self, t: T) {
        let _ = self.0.extra.set(Box::new(t));
    }
    pub(crate) fn imp(&self) -> &dyn Imp {
        &*self.0.imp
    }

    // ------------------------------------------------ ağaç

    pub fn parent(&self) -> Option<Widget> {
        self.0.parent.borrow().upgrade().map(Widget)
    }
    pub(crate) fn kids(&self) -> Vec<Widget> {
        self.0.kids.borrow().clone()
    }
    pub(crate) fn n_kids(&self) -> usize {
        self.0.kids.borrow().len()
    }
    pub fn first_child(&self) -> Option<Widget> {
        self.0.kids.borrow().first().cloned()
    }
    pub fn last_child(&self) -> Option<Widget> {
        self.0.kids.borrow().last().cloned()
    }
    fn sibling(&self, d: isize) -> Option<Widget> {
        let p = self.parent()?;
        let k = p.0.kids.borrow();
        let i = k.iter().position(|k| k == self)? as isize + d;
        if i < 0 { None } else { k.get(i as usize).cloned() }
    }
    pub fn next_sibling(&self) -> Option<Widget> {
        self.sibling(1)
    }
    pub fn prev_sibling(&self) -> Option<Widget> {
        self.sibling(-1)
    }
    pub fn is_ancestor(&self, of: &impl Class) -> bool {
        let mut p = Some(self.clone());
        while let Some(x) = p {
            p = x.parent();
            if p.as_ref() == Some(of.as_ref()) {
                return true;
            }
        }
        false
    }
    pub fn ancestor(&self, t: &'static str) -> Option<Widget> {
        let mut p = Some(self.clone());
        while let Some(x) = p {
            if x.0.chain.contains(&t) {
                return Some(x);
            }
            p = x.parent();
        }
        None
    }
    pub fn ancestor_of<T: Class>(&self) -> Option<T> {
        self.ancestor(T::NAME).map(T::from_widget)
    }
    /// Çocuğu `at` sırasına ekler (yoksa sona).
    pub(crate) fn insert_kid(&self, k: &Widget, at: Option<usize>) {
        k.unparent();
        *k.0.parent.borrow_mut() = Rc::downgrade(&self.0);
        let (first, n) = {
            let mut v = self.0.kids.borrow_mut();
            let n = v.len();
            let i = at.unwrap_or(n).min(n);
            v.insert(i, k.clone());
            (i, v.len())
        };
        k.clear_style();
        k.inherit_disabled();
        // İlk/son çocuk seçicileri komşuları etkiler.
        self.restyle_edges(first, n);
        k.0.needs_alloc.set(true);
        self.queue_resize();
        k.update_mapped();
        crate::actions::relink(k);
    }
    fn restyle_edges(&self, i: usize, n: usize) {
        let k = self.0.kids.borrow().clone();
        for j in [i.checked_sub(1), (i + 1 < n).then_some(i + 1)].into_iter().flatten() {
            if let Some(k) = k.get(j) {
                k.restyle(0);
            }
        }
    }
    pub(crate) fn add(&self, k: &Widget) {
        self.insert_kid(k, None);
    }
    pub fn set_parent(&self, p: &impl Class) {
        // Açılır pencereler üstlerinin çocuk listesine girmez; eylem ve stil zinciri için bağlıdır.
        if self.0.chain.contains(&"Popover") {
            self.unparent();
            *self.0.parent.borrow_mut() = Rc::downgrade(&p.as_ref().0);
            self.clear_style();
            crate::actions::relink(self);
        } else {
            p.as_ref().add(self);
        }
    }
    pub fn unparent(&self) {
        let Some(p) = self.parent() else { return };
        if self.0.chain.contains(&"Popover") {
            crate::popover::Popover::from_widget(self.clone()).popdown();
        }
        if self.0.is_mapped.get() {
            self.damage();
        }
        if let Some(s) = self.surface() {
            s.forget(self);
        }
        let (i, n) = {
            let mut v = p.0.kids.borrow_mut();
            let i = v.iter().position(|k| k == self);
            if let Some(i) = i {
                v.remove(i);
            }
            (i, v.len())
        };
        *self.0.parent.borrow_mut() = Weak::new();
        self.update_mapped();
        if let Some(i) = i {
            if n > 0 {
                let k = p.0.kids.borrow().clone();
                for j in [i.checked_sub(1), (i < n).then_some(i)].into_iter().flatten() {
                    k[j].restyle(0);
                }
            }
            p.queue_resize();
        }
    }
    /// İçteki bütün sinyalleri ve denetleyicileri bırakır; kapanan pencere/diyalog/sekme için.
    pub(crate) fn dispose_tree(&self) {
        if self.0.destroyed.replace(true) {
            return;
        }
        for f in self.0.destroy.list() {
            f(self);
        }
        for k in self.kids() {
            k.dispose_tree();
        }
        self.0.imp.dispose(self);
        let dead = std::mem::take(&mut *self.0.ctrls.borrow_mut());
        drop(dead);
        let dead = std::mem::take(&mut *self.0.notify.borrow_mut());
        drop(dead);
        self.0.map.clear();
        self.0.unmap.clear();
        self.0.destroy.clear();
        self.0.query_tooltip.clear();
        let dead = self.0.action.borrow_mut().take();
        drop(dead);
        let dead = std::mem::take(&mut *self.0.groups.borrow_mut());
        for (_, g) in &dead {
            g.clear();
        }
    }
    pub(crate) fn surface(&self) -> Option<Rc<Surface>> {
        let mut w = self.clone();
        loop {
            if let Some(s) = w.0.surface.borrow().upgrade() {
                return Some(s);
            }
            if w.0.chain.contains(&"Popover") {
                return None;
            }
            w = w.parent()?;
        }
    }
    /// Üst düzey pencere (açılır pencerelerden dışarı da çıkar).
    pub fn root(&self) -> Option<Widget> {
        let mut w = self.clone();
        loop {
            if w.0.chain.contains(&"Window") {
                return Some(w);
            }
            w = w.parent()?;
        }
    }

    // ------------------------------------------------ özellikler

    pub fn css_name(&self) -> &'static str {
        self.0.tag.get()
    }
    pub fn set_css_name(&self, n: &'static str) {
        self.0.tag.set(n);
    }
    pub fn set_widget_name(&self, n: &str) {
        *self.0.name.borrow_mut() = n.to_string();
    }
    pub fn widget_name(&self) -> String {
        self.0.name.borrow().clone()
    }
    pub fn add_css_class(&self, c: &str) {
        {
            let mut v = self.0.classes.borrow_mut();
            if v.iter().any(|x| **x == *c) {
                return;
            }
            v.push(c.into());
        }
        self.restyle(u32::MAX);
    }
    pub fn remove_css_class(&self, c: &str) {
        {
            let mut v = self.0.classes.borrow_mut();
            let Some(i) = v.iter().position(|x| **x == *c) else { return };
            v.remove(i);
        }
        self.restyle(u32::MAX);
    }
    /// `:checked` durumu (açılır ok gibi kendi parçaları için).
    pub fn set_checked_state(&self, on: bool) {
        self.set_state(st::CHECKED, on);
    }
    pub fn has_css_class(&self, c: &str) -> bool {
        self.has_class(c)
    }
    pub fn css_classes(&self) -> Vec<String> {
        self.0.classes.borrow().iter().map(|c| c.to_string()).collect()
    }
    pub(crate) fn toggle_class(&self, c: &str, on: bool) {
        if on { self.add_css_class(c) } else { self.remove_css_class(c) }
    }
    pub fn halign(&self) -> Align {
        self.0.halign.get()
    }
    pub fn set_halign(&self, a: Align) {
        if self.0.halign.replace(a) != a {
            self.queue_resize();
        }
    }
    pub fn valign(&self) -> Align {
        self.0.valign.get()
    }
    pub fn set_valign(&self, a: Align) {
        if self.0.valign.replace(a) != a {
            self.queue_resize();
        }
    }
    pub fn set_hexpand(&self, e: bool) {
        self.0.hexpand.set(Some(e));
        self.queue_resize();
    }
    pub fn set_vexpand(&self, e: bool) {
        self.0.vexpand.set(Some(e));
        self.queue_resize();
    }
    fn set_margin(&self, i: usize, v: i32) {
        let mut m = self.0.margin.get();
        if m[i] != v {
            m[i] = v;
            self.0.margin.set(m);
            self.queue_resize();
        }
    }
    /// Dört kenara aynı boşluk.
    pub fn set_margins(&self, v: i32) {
        self.set_margin_top(v);
        self.set_margin_end(v);
        self.set_margin_bottom(v);
        self.set_margin_start(v);
    }
    pub fn set_margin_top(&self, v: i32) {
        self.set_margin(0, v);
    }
    pub fn set_margin_end(&self, v: i32) {
        self.set_margin(1, v);
    }
    pub fn set_margin_bottom(&self, v: i32) {
        self.set_margin(2, v);
    }
    pub fn set_margin_start(&self, v: i32) {
        self.set_margin(3, v);
    }
    pub fn set_size_request(&self, w: i32, h: i32) {
        if self.0.req.replace((w, h)) != (w, h) {
            self.queue_resize();
        }
    }
    pub fn set_width_request(&self, w: i32) {
        self.set_size_request(w, self.0.req.get().1);
    }
    pub fn set_height_request(&self, h: i32) {
        self.set_size_request(self.0.req.get().0, h);
    }
    pub fn set_overflow(&self, o: Overflow) {
        self.0.overflow.set(o);
        self.queue_draw();
    }
    pub fn set_opacity(&self, o: f64) {
        if self.0.opacity.replace(o) != o {
            self.queue_draw();
        }
    }
    pub fn opacity(&self) -> f64 {
        self.0.opacity.get()
    }
    pub fn set_can_target(&self, t: bool) {
        self.0.can_target.set(t);
    }
    pub fn can_target(&self) -> bool {
        self.0.can_target.get()
    }
    pub fn set_can_focus(&self, t: bool) {
        self.0.can_focus.set(t);
    }
    pub fn can_focus(&self) -> bool {
        self.0.can_focus.get()
    }
    pub fn set_focusable(&self, t: bool) {
        self.0.focusable.set(t);
    }
    pub fn focusable(&self) -> bool {
        self.0.focusable.get()
    }
    pub fn set_focus_on_click(&self, t: bool) {
        self.0.focus_on_click.set(t);
    }
    pub(crate) fn focus_on_click(&self) -> bool {
        self.0.focus_on_click.get()
    }
    pub fn set_cursor_from_name(&self, n: Option<&str>) {
        let n = n.map(str::to_string);
        if *self.0.cursor.borrow() != n {
            *self.0.cursor.borrow_mut() = n;
            if let Some(s) = self.surface() {
                s.update_cursor();
            }
        }
    }
    pub fn set_tooltip_text(&self, t: Option<&str>) {
        *self.0.tooltip.borrow_mut() = t.filter(|t| !t.is_empty()).map(str::to_string);
        self.0.tooltip_markup.set(false);
        crate::tooltip::refresh(self);
    }
    pub fn tooltip_text(&self) -> Option<String> {
        self.0.tooltip.borrow().clone()
    }
    pub fn set_has_tooltip(&self, _on: bool) {}
    pub fn connect_query_tooltip<F: Fn(&Widget, i32, i32, bool, &Tooltip) -> bool + 'static>(&self, f: F) {
        self.0.query_tooltip.add(Rc::new(f));
    }

    // ------------------------------------------------ görünürlük ve durum

    pub fn is_visible(&self) -> bool {
        self.0.visible.get()
    }
    pub fn get_visible(&self) -> bool {
        self.0.visible.get()
    }
    pub fn set_visible(&self, v: bool) {
        if self.0.visible.get() == v {
            return;
        }
        if !v && self.0.is_mapped.get() {
            self.damage();
        }
        self.0.visible.set(v);
        if self.0.chain.contains(&"Window") {
            crate::window::visibility(self, v);
        }
        if let Some(p) = self.parent() {
            for k in p.kids() {
                k.restyle(0);
            }
            p.queue_resize();
        }
        self.update_mapped();
        self.notify("visible");
    }
    pub(crate) fn child_visible(&self) -> bool {
        self.0.child_visible.get()
    }
    pub(crate) fn set_child_visible(&self, v: bool) {
        if self.0.child_visible.get() != v {
            if !v && self.0.is_mapped.get() {
                self.damage();
            }
            self.0.child_visible.set(v);
            self.update_mapped();
            self.0.needs_alloc.set(true);
        }
    }
    pub fn is_mapped(&self) -> bool {
        self.0.is_mapped.get()
    }
    pub(crate) fn update_mapped(&self) {
        let on = self.0.visible.get()
            && self.0.child_visible.get()
            && match self.0.surface.borrow().upgrade() {
                Some(s) => s.is_mapped(),
                None => !self.0.chain.contains(&"Popover") && self.parent().is_some_and(|p| p.0.is_mapped.get()),
            };
        if self.0.is_mapped.get() == on {
            return;
        }
        self.0.is_mapped.set(on);
        if on {
            self.0.redraw.set(true);
            self.0.needs_alloc.set(true);
            self.0.imp.mapped(self, true);
            for f in self.0.map.list() {
                f(self);
            }
        }
        for k in self.kids() {
            k.update_mapped();
        }
        if !on {
            *self.0.trans.borrow_mut() = None;
            self.0.imp.mapped(self, false);
            for f in self.0.unmap.list() {
                f(self);
            }
            if let Some(s) = self.surface() {
                s.unmapped(self);
            }
        }
    }
    pub(crate) fn has_state(&self, s: u32) -> bool {
        self.0.state.get() & s != 0
    }
    pub(crate) fn set_state(&self, s: u32, on: bool) {
        let old = self.0.state.get();
        let new = if on { old | s } else { old & !s };
        if old != new {
            self.0.state.set(new);
            self.restyle(old ^ new);
            self.0.imp.state_changed(self);
        }
    }
    pub fn is_sensitive(&self) -> bool {
        !self.has_state(st::DISABLED)
    }
    /// Kendi duyarlılığı `extra` içinde değil, doğrudan durumda tutulur; üst kapalıysa çocuk da kapalıdır.
    pub fn set_sensitive(&self, on: bool) {
        self.0.sens_set(on);
        self.inherit_disabled();
    }
    fn inherit_disabled(&self) {
        let up = self.parent().is_some_and(|p| p.has_state(st::DISABLED));
        let dis = up || self.0.state.get() & SELF_DISABLED != 0;
        if dis != self.has_state(st::DISABLED) {
            self.set_state(st::DISABLED, dis);
            for k in self.kids() {
                k.inherit_disabled();
            }
        }
    }

    // ------------------------------------------------ sinyaller

    pub fn connect_map<F: Fn(&Widget) + 'static>(&self, f: F) {
        self.0.map.add(Rc::new(f));
    }
    pub fn connect_unmap<F: Fn(&Widget) + 'static>(&self, f: F) {
        self.0.unmap.add(Rc::new(f));
    }
    pub fn connect_destroy<F: Fn(&Widget) + 'static>(&self, f: F) {
        self.0.destroy.add(Rc::new(f));
    }
    pub(crate) fn on_notify(&self, name: &'static str, f: Rc<dyn Fn()>) -> SignalHandlerId {
        // Kimlikler ortak sayaçtan gelir.
        let s: Signal<dyn Fn()> = Signal::default();
        let id = s.add(f.clone());
        self.0.notify.borrow_mut().push((id.0, name, f));
        id
    }
    pub(crate) fn notify(&self, name: &str) {
        let l: Vec<Rc<dyn Fn()>> = self.0.notify.borrow().iter().filter(|n| n.1 == name).map(|n| n.2.clone()).collect();
        for f in l {
            f();
        }
    }
    pub(crate) fn get_bool(&self, name: &str) -> bool {
        match name {
            "visible" => self.is_visible(),
            n => self.0.imp.get_bool(self, n).unwrap_or(false),
        }
    }
    pub(crate) fn put_bool(&self, name: &str, v: bool) {
        match name {
            "visible" => self.set_visible(v),
            n => self.0.imp.set_bool(self, n, v),
        }
    }
    /// Mantıksal özellikleri birbirine bağlar.
    pub fn bind_property(&self, from: &'static str, to: &impl Class, prop: &'static str) -> Binding {
        Binding { a: self.weak(), an: from, b: to.as_ref().weak(), bn: prop, both: false, sync: false }
    }
    pub fn add_controller(&self, c: impl Into<Ctrl>) {
        let c = c.into();
        c.set_widget(self);
        self.0.ctrls.borrow_mut().push(c);
    }
    pub(crate) fn controllers(&self) -> Vec<Ctrl> {
        self.0.ctrls.borrow().clone()
    }

    // ------------------------------------------------ eylemler

    pub fn insert_action_group(&self, name: &str, g: Option<&SimpleActionGroup>) {
        self.0.groups.borrow_mut().retain(|x| x.0 != name);
        if let Some(g) = g {
            self.0.groups.borrow_mut().push((name.to_string(), g.clone()));
        }
        crate::actions::relink(self);
    }
    pub(crate) fn find_action(&self, detailed: &str) -> Option<SimpleAction> {
        let (p, n) = detailed.split_once('.')?;
        let mut w = Some(self.clone());
        while let Some(x) = w {
            if let Some(a) = x.0.groups.borrow().iter().find(|g| g.0 == p).and_then(|g| g.1.lookup_action(n)) {
                return Some(a);
            }
            w = x.parent();
        }
        if p == "app" { crate::app::Application::current().and_then(|a| a.lookup_action(n)) } else { None }
    }
    pub fn activate_action(&self, name: &str, p: Option<&Variant>) -> Result<(), crate::glib::BoolError> {
        match self.find_action(name) {
            Some(a) => {
                a.activate(p);
                Ok(())
            }
            None => Err(crate::glib::BoolError(format!("eylem yok: {name}"))),
        }
    }

    // ------------------------------------------------ odak

    pub fn has_focus(&self) -> bool {
        self.has_state(st::FOCUS)
    }
    /// Penceredeki odaklı widget.
    pub fn focus(&self) -> Option<Widget> {
        self.surface().and_then(|s| s.focus())
    }
    pub fn set_focus(&self, w: Option<&Widget>) {
        if let Some(s) = self.surface() {
            s.set_focus(w);
        }
    }
    /// Görünür ve ekranda mı?
    pub fn is_drawable(&self) -> bool {
        self.is_mapped()
    }
    /// Kendisi ya da ilk odaklanabilir torunu odağı alır.
    pub fn grab_focus(&self) -> bool {
        let Some(t) = self.focus_target() else { return false };
        match self.surface() {
            Some(s) => {
                s.set_focus(Some(&t));
                true
            }
            None => false,
        }
    }
    pub(crate) fn focus_target(&self) -> Option<Widget> {
        if !self.0.visible.get() || !self.0.child_visible.get() || self.has_state(st::DISABLED) || !self.0.can_focus.get() {
            return None;
        }
        if self.0.focusable.get() {
            return Some(self.clone());
        }
        self.0.kids.borrow().iter().find_map(|k| k.focus_target())
    }
    /// Odak sırasındaki bütün düğümler (Tab gezinmesi).
    pub(crate) fn focus_order(&self, out: &mut Vec<Widget>) {
        if !self.0.visible.get() || !self.0.child_visible.get() || self.has_state(st::DISABLED) || !self.0.can_focus.get() {
            return;
        }
        if self.0.focusable.get() {
            out.push(self.clone());
        }
        // Liste ve ızgarada Tab yalnız geçerli öğeye girer; oklar içeride gezer.
        for k in self.kids() {
            k.focus_order(out);
        }
    }

    // ------------------------------------------------ stil

    /// Hedef stil (geçişsiz).
    pub(crate) fn style(&self) -> Rc<Style> {
        if let Some(s) = self.0.style.borrow().as_ref() {
            return s.clone();
        }
        let s = self.compute_style();
        *self.0.style.borrow_mut() = Some(s.clone());
        s
    }
    fn compute_style(&self) -> Rc<Style> {
        let p = self.parent().map(|p| p.style());
        THEME.with(|t| {
            let rules = t.borrow().sheet.matching(self);
            let key = (p.as_ref().map_or(0, |p| Rc::as_ptr(p) as usize), rules);
            if let Some(s) = t.borrow().cache.get(&key) {
                return s.clone();
            }
            let mut t = t.borrow_mut();
            let s = Rc::new(t.sheet.compute(p.as_deref(), &key.1, &t.font));
            // Anahtar üst stilin adresini içerir; kendisi de önbellekte yaşadıkça adres yeniden kullanılmaz.
            t.cache.insert(key, s.clone());
            s
        })
    }
    pub(crate) fn clear_style(&self) {
        *self.0.style.borrow_mut() = None;
        *self.0.trans.borrow_mut() = None;
        self.0.cache.borrow_mut().clear();
        self.0.needs_alloc.set(true);
        self.0.redraw.set(true);
        self.0.imp.style_changed(self);
        for k in self.kids() {
            k.clear_style();
        }
    }
    /// `changed`: değişen durum bitleri (sınıf değişiminde hepsi).
    pub(crate) fn restyle(&self, changed: u32) {
        let Some(old) = self.0.style.borrow().clone() else { return };
        let new = self.compute_style();
        let deep = changed == u32::MAX || (changed != 0 && THEME.with(|t| t.borrow().sheet.state_affects_children(self, changed)));
        let same = Rc::ptr_eq(&old, &new);
        if same && !deep {
            return;
        }
        if !same {
            if new.transition > 0.0 && self.0.is_mapped.get() && crate::settings::animations() {
                let from = Rc::new(self.shown_style());
                *self.0.trans.borrow_mut() = Some((from, Instant::now(), new.transition));
                if let Some(s) = self.surface() {
                    s.animate(self);
                }
            } else {
                *self.0.trans.borrow_mut() = None;
            }
            *self.0.style.borrow_mut() = Some(new.clone());
            if old.same_layout(&new) {
                self.queue_draw();
            } else {
                self.damage();
                self.queue_resize();
            }
            self.0.imp.style_changed(self);
        }
        let inherited = old.color != new.color || old.font != new.font || old.icon_size != new.icon_size;
        if deep || inherited || !same {
            for k in self.kids() {
                k.restyle(if deep { u32::MAX } else { 0 });
            }
        }
    }
    /// Geçiş sürüyorsa ara stil.
    pub(crate) fn shown_style(&self) -> Style {
        let to = self.style();
        if let Some((from, at, dur)) = self.0.trans.borrow().as_ref() {
            let t = (at.elapsed().as_secs_f32() * 1000.0 / dur).min(1.0);
            // ease-out
            return from.lerp(&to, 1.0 - (1.0 - t) * (1.0 - t));
        }
        (*to).clone()
    }
    /// Stil geçişini bir adım ilerletir; bittiyse `false`.
    pub(crate) fn step_transition(&self) -> bool {
        let done = match self.0.trans.borrow().as_ref() {
            Some((_, at, dur)) => at.elapsed().as_secs_f32() * 1000.0 >= *dur,
            None => return false,
        };
        if done {
            *self.0.trans.borrow_mut() = None;
        }
        self.queue_draw();
        !done
    }
    pub fn color(&self) -> RGBA {
        self.shown_style().color
    }

    // ------------------------------------------------ ölçüm

    fn insets(&self) -> [i32; 4] {
        let s = self.style();
        [0, 1, 2, 3].map(|i| s.inset(i).round() as i32)
    }
    fn outer(&self) -> [i32; 4] {
        let (s, m) = (self.style(), self.0.margin.get());
        [0, 1, 2, 3].map(|i| s.margin[i].round() as i32 + m[i])
    }
    /// Kenar boşlukları dahil (en küçük, doğal).
    pub fn measure(&self, o: Orientation, for_size: i32) -> (i32, i32) {
        if !self.0.visible.get() {
            return (0, 0);
        }
        let mut fs = if o == Orientation::Horizontal { -1 } else { for_size };
        if fs >= 0 && self.0.halign.get() != Align::Fill {
            fs = fs.min(self.measure(Orientation::Horizontal, -1).1);
        }
        if let Some(c) = self.0.cache.borrow().iter().find(|c| c.0 == o && c.1 == fs) {
            return (c.2, c.3);
        }
        let (i, m) = (self.insets(), self.outer());
        let s = self.style();
        let inner = if fs >= 0 { (fs - m[1] - m[3] - i[1] - i[3]).max(0) } else { -1 };
        let (a, b) = self.0.imp.measure(self, o, inner);
        let req = self.0.req.get();
        let (css, rq, pad, mar) = match o {
            Orientation::Horizontal => (s.min_w, req.0, i[1] + i[3], m[1] + m[3]),
            Orientation::Vertical => (s.min_h, req.1, i[0] + i[2], m[0] + m[2]),
        };
        let min = (a.max(css.ceil() as i32) + pad).max(rq);
        let nat = (b.max(css.ceil() as i32) + pad).max(rq).max(min);
        let r = ((min + mar).max(0), (nat + mar).max(0));
        let mut c = self.0.cache.borrow_mut();
        if c.len() >= 6 {
            c.remove(1);
        }
        c.push((o, fs, r.0, r.1));
        r
    }
    pub fn preferred_size(&self) -> (i32, i32) {
        let w = self.measure(Orientation::Horizontal, -1).1;
        (w, self.measure(Orientation::Vertical, w).1)
    }
    pub(crate) fn expands(&self, o: Orientation) -> bool {
        if !self.0.visible.get() {
            return false;
        }
        let e = if o == Orientation::Horizontal { self.0.hexpand.get() } else { self.0.vexpand.get() };
        e.unwrap_or_else(|| self.0.kids.borrow().iter().any(|k| k.expands(o)))
    }
    pub fn queue_resize(&self) {
        self.0.redraw.set(true);
        let mut w = Some(self.clone());
        while let Some(x) = w {
            x.0.cache.borrow_mut().clear();
            x.0.needs_alloc.set(true);
            if let Some(s) = x.0.surface.borrow().upgrade() {
                s.request_layout();
                return;
            }
            if x.0.chain.contains(&"Popover") {
                return;
            }
            w = x.parent();
        }
    }
    /// Yalnız yeniden yerleştirir (ölçüler aynı; kaydırma konumu değişti gibi).
    pub fn queue_allocate(&self) {
        let mut w = Some(self.clone());
        while let Some(x) = w {
            x.0.needs_alloc.set(true);
            if let Some(s) = x.0.surface.borrow().upgrade() {
                s.request_layout();
                return;
            }
            w = x.parent();
        }
    }
    /// Yalnız konumu değişen kaydırılmış içerik: yeniden çizmek yerine `port`'taki görüntü kaydırılır.
    pub(crate) fn scroll_to(&self, x: i32, y: i32, w: i32, h: i32, port: &Widget) {
        let a = self.0.alloc.get();
        let fill = self.0.halign.get() == Align::Fill && self.0.valign.get() == Align::Fill && self.outer() == [0; 4];
        if fill && self.is_mapped() && !self.0.redraw.get() && (a.2, a.3) == (w, h) && (a.0, a.1) != (x, y) {
            let k = crate::settings::scale();
            crate::surface::shift(port, (x - a.0) * k, (y - a.1) * k, &[]);
            self.0.alloc.set((x, y, w, h));
        }
    }
    /// Verilen alana (kenar boşlukları dahil) hizalamaya göre yerleşir.
    pub fn allocate(&self, x: i32, y: i32, w: i32, h: i32) {
        if !self.0.visible.get() {
            return;
        }
        let m = self.outer();
        let (mut x, mut y, mut w, mut h) = (x, y, w, h);
        let place = |a: Align, at: &mut i32, size: &mut i32, nat: i32| {
            let s = nat.min(*size);
            match a {
                Align::Fill => return,
                Align::Start => {}
                Align::End => *at += *size - s,
                Align::Center | Align::Baseline => *at += (*size - s) / 2,
            }
            *size = s;
        };
        if self.0.halign.get() != Align::Fill {
            place(self.0.halign.get(), &mut x, &mut w, self.measure(Orientation::Horizontal, -1).1);
        }
        if self.0.valign.get() != Align::Fill {
            place(self.0.valign.get(), &mut y, &mut h, self.measure(Orientation::Vertical, w).1);
        }
        let r = (x + m[3], y + m[0], (w - m[1] - m[3]).max(0), (h - m[0] - m[2]).max(0));
        let old = self.0.alloc.get();
        let need = self.0.needs_alloc.get();
        if old == r && !need {
            return;
        }
        let draw = old != r || self.0.redraw.get();
        if draw && self.0.is_mapped.get() {
            self.damage();
        }
        self.0.alloc.set(r);
        self.0.needs_alloc.set(false);
        self.0.redraw.set(false);
        if need || (old.2, old.3) != (r.2, r.3) {
            let i = self.insets();
            self.0.imp.allocate(self, (r.2 - i[1] - i[3]).max(0), (r.3 - i[0] - i[2]).max(0));
        }
        if draw && self.0.is_mapped.get() {
            self.damage();
        }
    }
    /// İçerik kutusu genişliği.
    pub fn width(&self) -> i32 {
        let i = self.insets();
        (self.0.alloc.get().2 - i[1] - i[3]).max(0)
    }
    pub fn height(&self) -> i32 {
        let i = self.insets();
        (self.0.alloc.get().3 - i[0] - i[2]).max(0)
    }
    pub(crate) fn alloc(&self) -> (i32, i32, i32, i32) {
        self.0.alloc.get()
    }
    pub fn scale_factor(&self) -> i32 {
        crate::settings::scale()
    }

    // ------------------------------------------------ koordinatlar

    /// İçerik başlangıcının yüzeydeki konumu.
    pub(crate) fn origin(&self) -> (f64, f64) {
        let (mut x, mut y) = (0.0, 0.0);
        let mut w = Some(self.clone());
        while let Some(k) = w {
            let a = k.0.alloc.get();
            let i = k.insets();
            let s = k.style().shift;
            x += a.0 as f64 + i[3] as f64 + s.0 as f64;
            y += a.1 as f64 + i[0] as f64 + s.1 as f64;
            if k.0.surface.borrow().upgrade().is_some() {
                break;
            }
            w = k.parent();
        }
        (x, y)
    }
    /// Kenarlık kutusunun yüzeydeki yeri.
    pub(crate) fn abs_rect(&self) -> Rect {
        let (x, y) = self.origin();
        let i = self.insets();
        let a = self.0.alloc.get();
        Rect::new((x - i[3] as f64) as f32, (y - i[0] as f64) as f32, a.2 as f32, a.3 as f32)
    }
    /// Kenarlık kutusunu `target`'ın içerik koordinatlarında verir.
    /// Bileşen ağacının dökümü (yerleşim denetimi için).
    pub fn dump(&self) -> String {
        fn go(w: &Widget, root: &Widget, d: usize, out: &mut String) {
            let r = w.compute_bounds(root).unwrap_or_default();
            let c = w.css_classes().join(".");
            let n = w.measure(Orientation::Horizontal, -1);
            let t = w.downcast_ref::<crate::Label>().map(|l| format!(" {:?}", l.text().chars().take(40).collect::<String>())).unwrap_or_default();
            out.push_str(&format!("{}{} {} {} [{},{} {}x{}] {:?}{}{}\n", "  ".repeat(d), w.0.chain[0], w.0.tag.get(), c, r.x(), r.y(), r.width(), r.height(), n, if w.is_drawable() { "" } else { " gizli" }, t));
            for k in w.kids() {
                go(&k, root, d + 1, out);
            }
        }
        let mut s = String::new();
        let mut root = self.clone();
        while let Some(p) = root.parent() {
            root = p;
        }
        go(self, &root, 0, &mut s);
        s
    }
    pub fn compute_bounds(&self, target: &impl Class) -> Option<Rect> {
        let t = target.as_ref();
        if !self.same_tree(t) {
            return None;
        }
        let (r, o) = (self.abs_rect(), t.origin());
        Some(r.shift(-o.0 as f32, -o.1 as f32))
    }
    fn same_tree(&self, o: &Widget) -> bool {
        match (self.surface(), o.surface()) {
            (Some(a), Some(b)) => Rc::ptr_eq(&a, &b),
            _ => false,
        }
    }
    pub fn compute_point(&self, target: &impl Class, p: &Point) -> Option<Point> {
        let t = target.as_ref();
        if !self.same_tree(t) {
            return None;
        }
        let (a, b) = (self.origin(), t.origin());
        Some(Point::new(p.x + (a.0 - b.0) as f32, p.y + (a.1 - b.1) as f32))
    }
    pub fn contains(&self, x: f64, y: f64) -> bool {
        let (i, a) = (self.insets(), self.0.alloc.get());
        x >= -(i[3] as f64) && y >= -(i[0] as f64) && x < (a.2 - i[3]) as f64 && y < (a.3 - i[0]) as f64
    }
    /// İçerik koordinatlarındaki noktanın altındaki en derin hedef.
    pub fn pick(&self, x: f64, y: f64, _f: PickFlags) -> Option<Widget> {
        if !self.0.visible.get() || !self.0.child_visible.get() || !self.0.can_target.get() {
            return None;
        }
        let inside = self.contains(x, y);
        if !inside && self.0.overflow.get() == Overflow::Hidden {
            return None;
        }
        for k in self.kids().iter().rev() {
            let (a, i, s) = (k.0.alloc.get(), k.insets(), k.style().shift);
            if let Some(w) = k.pick(x - (a.0 + i[3]) as f64 - s.0 as f64, y - (a.1 + i[0]) as f64 - s.1 as f64, PickFlags::DEFAULT) {
                return Some(w);
            }
        }
        inside.then(|| self.clone())
    }

    // ------------------------------------------------ çizim

    pub fn queue_draw(&self) {
        if self.0.is_mapped.get() {
            self.damage();
        }
    }
    /// Kenarlık kutusunu, gölge ve dış çizgi payıyla kirletir.
    pub(crate) fn damage(&self) {
        let Some(s) = self.surface() else { return };
        s.damage(&self.abs_rect().grow(self.ink()));
    }
    /// İçerik koordinatlarında bir parçayı kirletir.
    pub fn queue_draw_area(&self, x: f32, y: f32, w: f32, h: f32) {
        if !self.0.is_mapped.get() {
            return;
        }
        if let Some(s) = self.surface() {
            let o = self.origin();
            s.damage(&Rect::new(x + o.0 as f32, y + o.1 as f32, w, h));
        }
    }
    fn ink(&self) -> f32 {
        let f = |s: &Style| {
            let mut m: f32 = 0.0;
            for h in &s.shadows {
                if !h.inset {
                    m = m.max(h.blur * 1.5 + h.spread + h.dx.abs().max(h.dy.abs()) + 1.0);
                }
            }
            m.max(s.outline_w + s.outline_off)
        };
        let a = self.0.style.borrow().as_ref().map_or(0.0, |s| f(s));
        let b = self.0.trans.borrow().as_ref().map_or(0.0, |t| f(&t.0));
        a.max(b)
    }
    /// İçerik kutusunun yüzeyde görünen parçası (üstlerinin içinde kalan kısım).
    pub(crate) fn shown_rect(&self) -> Rect {
        let i = self.insets().map(|v| v as f32);
        let mut r = self.abs_rect().inset(i[0], i[1], i[2], i[3]);
        let mut w = self.parent();
        while let Some(p) = w {
            r = r.intersect(&p.abs_rect());
            w = if p.0.surface.borrow().upgrade().is_some() { None } else { p.parent() };
        }
        r
    }
    /// Bu widget'ın içeriği kayarken yerinde duran çizimler: üstüne ya da altına binen kardeşler,
    /// yuvarlak köşeler, kenar çizgileri. İçerik katı biçimde kaydırılamıyorsa `false`.
    pub(crate) fn fixed_over(&self, r: &Rect, out: &mut Vec<Rect>) -> bool {
        let mut cur = self.clone();
        loop {
            let s = cur.style();
            if s.opacity < 0.999 || cur.0.opacity.get() < 0.999 || matches!(s.bg_image, crate::css::BgImage::Linear(..)) {
                return false;
            }
            let b = cur.abs_rect();
            let mut edges = |e: f32| {
                out.push(Rect::new(b.x, b.y, b.w, e));
                out.push(Rect::new(b.x, b.b() - e, b.w, e));
                out.push(Rect::new(b.x, b.y, e, b.h));
                out.push(Rect::new(b.r() - e, b.y, e, b.h));
            };
            if s.outline_w > 0.0 && s.outline_color.a > 0.0 && s.outline_off < 0.0 {
                edges(-s.outline_off);
            }
            let inset = s.shadows.iter().filter(|h| h.inset).map(|h| h.spread + h.dx.abs().max(h.dy.abs())).fold(0.0f32, f32::max);
            if inset > 0.0 {
                edges(inset.ceil());
            }
            let rad = s.radius.iter().copied().fold(0.0f32, f32::max).ceil();
            if rad > 0.0 && cur.0.overflow.get() == Overflow::Hidden {
                for (x, y) in [(b.x, b.y), (b.r() - rad, b.y), (b.x, b.b() - rad), (b.r() - rad, b.b() - rad)] {
                    out.push(Rect::new(x, y, rad, rad));
                }
            }
            if cur.0.surface.borrow().upgrade().is_some() {
                return true;
            }
            let Some(p) = cur.parent() else { return false };
            for k in p.kids() {
                if k != cur {
                    k.drawn_rects(r, out);
                }
            }
            cur = p;
        }
    }
    fn drawn_rects(&self, r: &Rect, out: &mut Vec<Rect>) {
        if !self.is_mapped() || self.0.opacity.get() <= 0.001 {
            return;
        }
        let s = self.style();
        if s.opacity <= 0.001 && self.0.trans.borrow().is_none() {
            return;
        }
        let kids = self.kids();
        let own = s.bg.a > 0.0 || !matches!(s.bg_image, crate::css::BgImage::None) || !s.shadows.is_empty() || s.outline_w > 0.0 || s.border.iter().any(|b| *b > 0.0);
        if own || kids.is_empty() {
            let b = self.abs_rect().grow(self.ink().max(1.0));
            if !b.intersect(r).is_empty() {
                out.push(b);
            }
        }
        for k in kids {
            k.drawn_rects(r, out);
        }
    }
    pub(crate) fn draw_kids(&self, p: &mut Painter) {
        for k in self.kids() {
            k.render(p);
        }
    }
    /// Üstün içerik koordinatlarında kendini çizer.
    pub(crate) fn render(&self, p: &mut Painter) {
        if !self.0.visible.get() || !self.0.child_visible.get() {
            return;
        }
        let a = self.0.alloc.get();
        let r = Rect::new(a.0 as f32, a.1 as f32, a.2 as f32, a.3 as f32);
        let ink = self.ink();
        if !p.visible(&r.grow(ink.max(if self.0.overflow.get() == Overflow::Hidden { 0.0 } else { 40.0 }))) {
            return;
        }
        let s = self.shown_style();
        let op = s.opacity as f64 * self.0.opacity.get();
        if op <= 0.001 {
            return;
        }
        let group = op < 0.999;
        if group {
            p.push_opacity_in(op, &r.grow(ink));
        }
        let r = r.shift(s.shift.0, s.shift.1);
        draw_box(p, &r, &s);
        let i = self.insets();
        let clip = self.0.overflow.get() == Overflow::Hidden;
        if clip {
            let b = s.border;
            let rad = [0, 1, 2, 3].map(|k| (s.radius[k] - b[0].max(b[1])).max(0.0));
            p.push_rounded_clip(&RoundedRect { rect: r.inset(b[0], b[1], b[2], b[3]), r: rad });
        }
        p.translate(&Point::new(r.x + i[3] as f32, r.y + i[0] as f32));
        self.0.imp.draw(self, p);
        p.pop();
        if clip {
            p.pop();
        }
        if s.outline_w > 0.0 && s.outline_color.a > 0.0 {
            let o = r.grow(s.outline_off);
            let rad = s.radius.map(|v| if v > 0.0 { (v + s.outline_off).max(0.0) } else { 0.0 });
            p.fill_ring(&o.grow(s.outline_w), rad.map(|v| if v > 0.0 { v + s.outline_w } else { 0.0 }), &o, rad, &s.outline_color);
        }
        if group {
            p.pop();
        }
    }

    // ------------------------------------------------ kare geri çağrıları

    pub fn add_tick_callback<F: Fn(&Widget, &FrameClock) -> ControlFlow + 'static>(&self, f: F) -> TickCallbackId {
        crate::surface::add_tick(self, Rc::new(f))
    }
}
const SELF_DISABLED: u32 = 1 << 20;
impl Node {
    pub(crate) fn chain_is(&self, n: &str) -> bool {
        self.chain.iter().any(|c| *c == n)
    }
    /// Boyutu değişmese de yeniden yerleştirilsin.
    pub(crate) fn touch(&self) {
        self.needs_alloc.set(true);
    }
    fn sens_set(&self, on: bool) {
        let s = self.state.get();
        self.state.set(if on { s & !SELF_DISABLED } else { s | SELF_DISABLED });
    }
}

#[derive(Clone, Copy)]
pub struct PickFlags;
impl PickFlags {
    pub const DEFAULT: PickFlags = PickFlags;
}
pub struct FrameClock(pub(crate) i64);
impl FrameClock {
    /// Karenin zamanı (µs, tekdüze saat).
    pub fn frame_time(&self) -> i64 {
        self.0
    }
}
pub struct TickCallbackId(pub(crate) u64);
impl TickCallbackId {
    pub fn remove(self) {
        crate::surface::remove_tick(self.0);
    }
}

pub struct Binding {
    a: WeakRef<Widget>,
    an: &'static str,
    b: WeakRef<Widget>,
    bn: &'static str,
    both: bool,
    sync: bool,
}
impl Binding {
    pub fn bidirectional(mut self) -> Self {
        self.both = true;
        self
    }
    pub fn sync_create(mut self) -> Self {
        self.sync = true;
        self
    }
    pub fn build(self) {
        let (Some(a), Some(b)) = (self.a.upgrade(), self.b.upgrade()) else { return };
        let link = |x: &Widget, xn: &'static str, y: &Widget, yn: &'static str| {
            let (wx, wy) = (x.weak(), y.weak());
            x.on_notify(
                xn,
                Rc::new(move || {
                    if let (Some(x), Some(y)) = (wx.upgrade(), wy.upgrade()) {
                        let v = x.get_bool(xn);
                        if y.get_bool(yn) != v {
                            y.put_bool(yn, v);
                        }
                    }
                }),
            );
        };
        link(&a, self.an, &b, self.bn);
        if self.both {
            link(&b, self.bn, &a, self.an);
        }
        if self.sync {
            b.put_bool(self.bn, a.get_bool(self.an));
        }
    }
}

// ---------------------------------------------------------------- CSS kutusu

pub(crate) fn draw_box(p: &mut Painter, r: &Rect, s: &Style) {
    // GTK 4.14 gölgeleri yazılış sırasıyla çizer (sonuncusu üstte kalır).
    for h in s.shadows.iter() {
        if !h.inset {
            p.shadow(r, s.radius, h.dx, h.dy, h.blur, h.spread, &h.color);
        }
    }
    let b = s.border;
    let inner = r.inset(b[0], b[1], b[2], b[3]);
    let irad = [b[3].max(b[0]), b[0].max(b[1]), b[1].max(b[2]), b[2].max(b[3])];
    let irad = [0, 1, 2, 3].map(|i| (s.radius[i] - irad[i]).max(0.0));
    let (br, brad) = match s.bg_clip {
        Clip::Border => (*r, s.radius),
        Clip::Padding => (inner, irad),
        Clip::Content => {
            let q = s.padding;
            (inner.inset(q[0], q[1], q[2], q[3]), irad.map(|v| (v - q[0]).max(0.0)))
        }
    };
    if s.bg.a > 0.0 {
        p.fill_round(&br, brad, &s.bg);
    }
    match &s.bg_image {
        BgImage::None => {}
        BgImage::Fill(c) => p.fill_round(&br, brad, c),
        BgImage::Linear(ang, stops) => {
            let a = ang.to_radians();
            let (dx, dy) = (a.sin(), -a.cos());
            let l = (br.w * dx).abs() + (br.h * dy).abs();
            let pos: Vec<(f32, RGBA)> = stops.iter().map(|(c, v, abs)| (if *abs { v / l.max(0.001) } else { *v }, *c)).collect();
            let (w, h) = (br.w, br.h);
            let area = if let (true, Some(last)) = (*ang == 180.0 && stops.iter().all(|s| s.2 || s.1 == 0.0), stops.last()) {
                Rect { h: br.h.min(last.1.max(1.0)), ..br }
            } else {
                br
            };
            p.fill_round_with(&area, if area == br { brad } else { [0.0; 4] }, |x, y| {
                let t = ((x - w / 2.0) * dx + (y - h / 2.0) * dy) / l.max(0.001) + 0.5;
                let mut c = pos[0].1;
                for k in pos.windows(2) {
                    if t >= k[1].0 {
                        c = k[1].1;
                    } else if t > k[0].0 {
                        c = k[0].1.lerp(&k[1].1, (t - k[0].0) / (k[1].0 - k[0].0).max(1e-6));
                        break;
                    }
                }
                c
            });
        }
    }
    for h in s.shadows.iter().rev() {
        if h.inset {
            let hole = inner.inset(h.spread, h.spread, h.spread, h.spread).shift(h.dx, h.dy);
            p.fill_ring(&inner, irad, &hole, irad.map(|v| (v - h.spread).max(0.0)), &h.color);
        }
    }
    if b.iter().any(|w| *w > 0.0) && s.border_color.a > 0.0 {
        match s.border_style {
            LineStyle::Solid | LineStyle::None => p.fill_ring(r, s.radius, &inner, irad, &s.border_color),
            st => dashes(p, r, s, st),
        }
    }
}
/// Kesikli/noktalı kenarlık: çevre boyunca eşit aralıklı parçalar.
fn dashes(p: &mut Painter, r: &Rect, s: &Style, st: LineStyle) {
    let w = s.border.iter().copied().fold(0.0f32, f32::max);
    let (on, off) = if st == LineStyle::Dotted { (w, w) } else { (w * 3.0, w * 3.0) };
    let only_top = s.border[0] > 0.0 && s.border[1] == 0.0 && s.border[2] == 0.0 && s.border[3] == 0.0;
    let c = &s.border_color;
    if only_top {
        let n = (r.w / (on + off)).floor().max(1.0);
        let step = r.w / n;
        let mut x = r.x + (step - on) / 2.0;
        for _ in 0..n as i32 {
            p.fill_round(&Rect::new(x, r.y, on, w), if st == LineStyle::Dotted { [w / 2.0; 4] } else { [0.0; 4] }, c);
            x += step;
        }
        return;
    }
    // Yuvarlak köşeli çerçeve: halkayı çevre uzunluğuna göre kesen küçük pencerelerle çizer.
    let inner = r.inset(s.border[0], s.border[1], s.border[2], s.border[3]);
    let irad = s.radius.map(|v| (v - w).max(0.0));
    let seg = on + off;
    let rad = s.radius[0].min(r.w / 2.0).min(r.h / 2.0);
    let mut draw = |q: Rect| {
        p.push_clip(&q);
        p.fill_ring(r, s.radius, &inner, irad, c);
        p.pop();
    };
    let mut x = r.x + rad;
    while x < r.r() - rad {
        let l = on.min(r.r() - rad - x);
        draw(Rect::new(x, r.y, l, w));
        draw(Rect::new(x, r.b() - w, l, w));
        x += seg;
    }
    let mut y = r.y + rad;
    while y < r.b() - rad {
        let l = on.min(r.b() - rad - y);
        draw(Rect::new(r.x, y, w, l));
        draw(Rect::new(r.r() - w, y, w, l));
        y += seg;
    }
    // Köşeler: yay boyunca her ikinci parça.
    let n = ((rad * std::f32::consts::FRAC_PI_2) / seg).ceil().max(1.0) as i32;
    for (cx, cy, a0) in [(r.x + rad, r.y + rad, 180.0f32), (r.r() - rad, r.y + rad, 270.0), (r.r() - rad, r.b() - rad, 0.0), (r.x + rad, r.b() - rad, 90.0)] {
        for i in 0..n {
            let a = (a0 + 90.0 * (i as f32 + 0.5) / n as f32).to_radians();
            let (x, y) = (cx + (rad - w / 2.0) * a.cos(), cy + (rad - w / 2.0) * a.sin());
            draw(Rect::new((x - on / 2.0).round(), (y - on / 2.0).round(), on, on));
        }
    }
}
