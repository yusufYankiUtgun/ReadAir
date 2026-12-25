//! gio karşılığı: menü modeli, eylemler, dosya ve dosya izleme.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::glib::{self, Signal, SignalHandlerId, Variant, VariantTy};

pub struct Cancellable;
impl Cancellable {
    pub const NONE: Option<&'static Cancellable> = None;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ApplicationFlags(pub u32);
impl ApplicationFlags {
    pub const HANDLES_OPEN: Self = Self(1);
    pub const NON_UNIQUE: Self = Self(2);
    pub fn contains(self, o: Self) -> bool {
        self.0 & o.0 == o.0
    }
}
impl std::ops::BitOrAssign for ApplicationFlags {
    fn bitor_assign(&mut self, o: Self) {
        self.0 |= o.0;
    }
}

// ---------------------------------------------------------------- menü

#[derive(Clone, Default)]
pub(crate) struct Item {
    pub label: Option<String>,
    pub action: Option<String>,
    pub target: Option<Variant>,
    pub accel: Option<String>,
    pub custom: Option<String>,
    pub destructive: bool,
    pub section: Option<Menu>,
    pub submenu: Option<Menu>,
}

#[derive(Clone, Default)]
pub struct MenuItem(Rc<RefCell<Item>>);
impl MenuItem {
    pub fn new(label: Option<&str>, detailed: Option<&str>) -> Self {
        let (action, target) = match detailed {
            Some(d) => {
                let (a, t) = glib::parse_detailed(d);
                (Some(a), t)
            }
            None => (None, None),
        };
        MenuItem(Rc::new(RefCell::new(Item { label: label.map(str::to_string), action, target, ..Default::default() })))
    }
    pub fn set_attribute_value(&self, name: &str, v: Option<&Variant>) {
        let s = v.and_then(|v| v.get::<String>());
        let mut i = self.0.borrow_mut();
        match name {
            "custom" => i.custom = s,
            "accel" => i.accel = s,
            "label" => i.label = s,
            _ => {}
        }
    }
}

#[derive(Clone, Default)]
pub struct Menu(Rc<RefCell<Vec<Item>>>);
impl Menu {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn append(&self, label: Option<&str>, detailed: Option<&str>) {
        self.append_item(&MenuItem::new(label, detailed));
    }
    pub fn append_destructive(&self, label: &str, action: &str) {
        let item = MenuItem::new(Some(label), Some(action));
        item.0.borrow_mut().destructive = true;
        self.append_item(&item);
    }
    pub fn append_item(&self, i: &MenuItem) {
        self.0.borrow_mut().push(i.0.borrow().clone());
    }
    pub fn append_section(&self, label: Option<&str>, m: &Menu) {
        self.0.borrow_mut().push(Item { label: label.map(str::to_string), section: Some(m.clone()), ..Default::default() });
    }
    pub fn append_submenu(&self, label: Option<&str>, m: &Menu) {
        self.0.borrow_mut().push(Item { label: label.map(str::to_string), submenu: Some(m.clone()), ..Default::default() });
    }
    pub fn n_items(&self) -> i32 {
        self.0.borrow().len() as i32
    }
    pub fn item_attribute_value(&self, i: i32, name: &str, _t: Option<&VariantTy>) -> Option<Variant> {
        let v = self.0.borrow();
        let it = v.get(i as usize)?;
        match name {
            "label" => it.label.clone().map(Variant::Str),
            "action" => it.action.clone().map(Variant::Str),
            "target" => it.target.clone(),
            "accel" => it.accel.clone().map(Variant::Str),
            _ => None,
        }
    }
    pub fn item_link(&self, i: i32, name: &str) -> Option<Menu> {
        let v = self.0.borrow();
        let it = v.get(i as usize)?;
        if name == "section" { it.section.clone() } else { it.submenu.clone() }
    }
    pub(crate) fn items(&self) -> Vec<Item> {
        self.0.borrow().clone()
    }
}

// ---------------------------------------------------------------- eylemler

type ActionFn = dyn Fn(&SimpleAction, Option<&Variant>);
pub struct ActionData {
    name: String,
    ptype: Option<VariantTy>,
    enabled: Cell<bool>,
    state: RefCell<Option<Variant>>,
    activate: Signal<ActionFn>,
    change: Signal<ActionFn>,
    /// Bağlı widget'ların (düğme, menü) duyarlılığını ve işaretini güncelleyenler.
    notify: Signal<dyn Fn()>,
}

#[derive(Clone)]
pub struct SimpleAction(Rc<ActionData>);
impl PartialEq for SimpleAction {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}
impl SimpleAction {
    fn make(name: &str, ptype: Option<&VariantTy>, state: Option<Variant>) -> Self {
        SimpleAction(Rc::new(ActionData {
            name: name.to_string(),
            ptype: ptype.copied(),
            enabled: Cell::new(true),
            state: RefCell::new(state),
            activate: Signal::default(),
            change: Signal::default(),
            notify: Signal::default(),
        }))
    }
    pub fn new(name: &str, ptype: Option<&VariantTy>) -> Self {
        Self::make(name, ptype, None)
    }
    pub fn new_stateful(name: &str, ptype: Option<&VariantTy>, state: &Variant) -> Self {
        Self::make(name, ptype, Some(state.clone()))
    }
    pub fn name(&self) -> &str {
        &self.0.name
    }
    pub fn is_enabled(&self) -> bool {
        self.0.enabled.get()
    }
    pub fn set_enabled(&self, on: bool) {
        if self.0.enabled.replace(on) != on {
            self.changed();
        }
    }
    pub fn state(&self) -> Option<Variant> {
        self.0.state.borrow().clone()
    }
    pub fn set_state(&self, v: &Variant) {
        if self.0.state.borrow().as_ref() == Some(v) {
            return;
        }
        *self.0.state.borrow_mut() = Some(v.clone());
        self.changed();
    }
    fn changed(&self) {
        for f in self.0.notify.list() {
            f();
        }
    }
    pub(crate) fn on_notify(&self, f: Rc<dyn Fn()>) -> SignalHandlerId {
        self.0.notify.add(f)
    }
    pub(crate) fn off_notify(&self, id: &SignalHandlerId) {
        self.0.notify.remove(id);
    }
    pub(crate) fn takes_param(&self) -> bool {
        self.0.ptype.is_some()
    }
    pub fn connect_activate<F: Fn(&SimpleAction, Option<&Variant>) + 'static>(&self, f: F) -> SignalHandlerId {
        self.0.activate.add(Rc::new(f))
    }
    pub fn connect_change_state<F: Fn(&SimpleAction, Option<&Variant>) + 'static>(&self, f: F) -> SignalHandlerId {
        self.0.change.add(Rc::new(f))
    }
    pub fn change_state(&self, v: &Variant) {
        let l = self.0.change.list();
        if l.is_empty() {
            self.set_state(v);
        }
        for f in l {
            f(self, Some(v));
        }
    }
    pub fn activate(&self, param: Option<&Variant>) {
        if !self.is_enabled() {
            return;
        }
        let l = self.0.activate.list();
        if l.is_empty() {
            // Durumlu eylemin varsayılan davranışı: parametre yeni durum, yoksa mantıksal durum çevrilir.
            match (param, self.state()) {
                (Some(p), Some(_)) => self.change_state(p),
                (None, Some(Variant::Bool(b))) => self.change_state(&Variant::Bool(!b)),
                _ => {}
            }
            return;
        }
        for f in l {
            f(self, param);
        }
    }
    /// Radyo/onay görünümü: hedefi olan eylemde durum == hedef, hedefsizde mantıksal durum.
    pub(crate) fn checked(&self, target: Option<&Variant>) -> Option<bool> {
        let s = self.state()?;
        match (target, &s) {
            (Some(t), s) => Some(t == s),
            (None, Variant::Bool(b)) => Some(*b),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
pub struct SimpleActionGroup(Rc<GroupData>);
#[derive(Default)]
pub struct GroupData {
    actions: RefCell<Vec<SimpleAction>>,
    changed: Signal<dyn Fn()>,
}
impl SimpleActionGroup {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add_action(&self, a: &SimpleAction) {
        {
            let mut v = self.0.actions.borrow_mut();
            v.retain(|x| x.name() != a.name());
            v.push(a.clone());
        }
        for f in self.0.changed.list() {
            f();
        }
    }
    pub fn lookup_action(&self, name: &str) -> Option<SimpleAction> {
        self.0.actions.borrow().iter().find(|a| a.name() == name).cloned()
    }
    pub fn activate_action(&self, name: &str, p: Option<&Variant>) {
        if let Some(a) = self.lookup_action(name) {
            a.activate(p);
        }
    }
    pub(crate) fn clear(&self) {
        let dead = std::mem::take(&mut *self.0.actions.borrow_mut());
        drop(dead);
    }
}

// ---------------------------------------------------------------- dosya

#[derive(Clone, Debug, PartialEq)]
pub struct File(PathBuf);
impl File {
    pub fn for_path(p: impl AsRef<Path>) -> Self {
        File(p.as_ref().to_path_buf())
    }
    pub fn path(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }
    pub fn uri(&self) -> String {
        // GFile göreli parçaları sadeleştirir.
        let mut out = PathBuf::new();
        for c in self.0.components() {
            match c {
                std::path::Component::ParentDir => {
                    out.pop();
                }
                std::path::Component::CurDir => {}
                c => out.push(c),
            }
        }
        glib::path_to_uri(&out)
    }
    pub fn monitor_file(&self, _f: FileMonitorFlags, _c: Option<&Cancellable>) -> Result<FileMonitor, glib::Error> {
        FileMonitor::new(&self.0)
    }
}

pub struct FileMonitorFlags;
impl FileMonitorFlags {
    pub const WATCH_MOVES: FileMonitorFlags = FileMonitorFlags;
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileMonitorEvent {
    Changed,
    ChangesDoneHint,
    Deleted,
    Created,
    Renamed,
    MovedIn,
    MovedOut,
}
type MonitorFn = dyn Fn(&FileMonitor, &File, Option<&File>, FileMonitorEvent);
struct MonitorData {
    fd: i32,
    path: PathBuf,
    changed: Signal<MonitorFn>,
}
/// Tek dosyayı üst klasörü üzerinden inotify ile izler (düzenleyiciler dosyayı yerine taşıyarak yazar).
#[derive(Clone)]
pub struct FileMonitor(Rc<MonitorData>);
impl Drop for MonitorData {
    fn drop(&mut self) {
        glib::remove_fd(self.fd);
        unsafe { libc::close(self.fd) };
    }
}
impl FileMonitor {
    fn new(path: &Path) -> Result<Self, glib::Error> {
        use std::os::unix::ffi::OsStrExt;
        let dir = path.parent().ok_or_else(|| glib::Error("klasör yok".into()))?;
        let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).map_err(|e| glib::Error(e.to_string()))?;
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(glib::Error(std::io::Error::last_os_error().to_string()));
        }
        let mask = libc::IN_MODIFY | libc::IN_CLOSE_WRITE | libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_ATTRIB;
        if unsafe { libc::inotify_add_watch(fd, c.as_ptr(), mask) } < 0 {
            let e = std::io::Error::last_os_error().to_string();
            unsafe { libc::close(fd) };
            return Err(glib::Error(e));
        }
        let m = FileMonitor(Rc::new(MonitorData { fd, path: path.to_path_buf(), changed: Signal::default() }));
        let w = Rc::downgrade(&m.0);
        glib::add_fd(fd, Rc::new(move || {
            if let Some(d) = w.upgrade() {
                FileMonitor(d).read();
            }
        }));
        Ok(m)
    }
    pub fn connect_changed<F: Fn(&FileMonitor, &File, Option<&File>, FileMonitorEvent) + 'static>(&self, f: F) {
        self.0.changed.add(Rc::new(f));
    }
    pub fn cancel(&self) {
        self.0.changed.clear();
    }
    fn read(&self) {
        use std::os::unix::ffi::OsStrExt;
        let mut buf = [0u8; 4096];
        let mut evs: Vec<(u32, u32, PathBuf)> = Vec::new();
        loop {
            let n = unsafe { libc::read(self.0.fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n <= 0 {
                break;
            }
            let mut i = 0usize;
            while i + 16 <= n as usize {
                let g = |o: usize| u32::from_ne_bytes(buf[i + o..i + o + 4].try_into().unwrap());
                let (mask, cookie, len) = (g(4), g(8), g(12) as usize);
                let name = &buf[i + 16..i + 16 + len];
                let name = &name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())];
                evs.push((mask, cookie, self.0.path.with_file_name(std::ffi::OsStr::from_bytes(name))));
                i += 16 + len;
            }
        }
        use FileMonitorEvent as E;
        let me = File(self.0.path.clone());
        let mut out: Vec<(File, Option<File>, E)> = Vec::new();
        for (mask, cookie, p) in &evs {
            let mine = *p == self.0.path;
            if mask & libc::IN_MOVED_FROM != 0 && mine {
                match evs.iter().find(|e| e.1 == *cookie && e.0 & libc::IN_MOVED_TO != 0) {
                    Some(to) => out.push((me.clone(), Some(File(to.2.clone())), E::Renamed)),
                    None => out.push((me.clone(), None, E::MovedOut)),
                }
            } else if mask & libc::IN_MOVED_TO != 0 && mine {
                match evs.iter().find(|e| e.1 == *cookie && e.0 & libc::IN_MOVED_FROM != 0) {
                    Some(from) => out.push((File(from.2.clone()), Some(me.clone()), E::Renamed)),
                    None => out.push((me.clone(), None, E::MovedIn)),
                }
            } else if mine {
                let e = if mask & libc::IN_CLOSE_WRITE != 0 {
                    E::ChangesDoneHint
                } else if mask & libc::IN_MODIFY != 0 {
                    E::Changed
                } else if mask & libc::IN_CREATE != 0 {
                    E::Created
                } else if mask & libc::IN_DELETE != 0 {
                    E::Deleted
                } else {
                    continue;
                };
                if out.last().is_none_or(|l| l.2 != e) {
                    out.push((me.clone(), None, e));
                }
            }
        }
        for (f, o, e) in out {
            for h in self.0.changed.list() {
                h(self, &f, o.as_ref(), e);
            }
        }
    }
}
