//! Uygulama: tek örnek, komut satırı, kısayollar, pencere listesi, ana döngü.

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::rc::Rc;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask};

use crate::gio::{ApplicationFlags, File, SimpleAction, SimpleActionGroup};
use crate::glib::{self, ExitCode, Signal, Variant};
use crate::widget::{KeyEvent, Widget};
use crate::window::{ApplicationWindow, Window};
use crate::Class;

type OpenFn = dyn Fn(&Application, &[File], &str);
struct AppData {
    id: String,
    flags: ApplicationFlags,
    actions: SimpleActionGroup,
    /// (eylem adı, hedef, kısayol metni, değiştiriciler, tuş)
    accels: RefCell<Vec<(String, Option<Variant>, String, u32, u32)>>,
    windows: RefCell<Vec<ApplicationWindow>>,
    startup: Signal<dyn Fn(&Application)>,
    activate: Signal<dyn Fn(&Application)>,
    open: Signal<OpenFn>,
    shutdown: Signal<dyn Fn(&Application)>,
    startup_id: RefCell<Option<String>>,
    files: RefCell<Vec<PathBuf>>,
    time: Cell<u32>,
}
#[derive(Clone)]
pub struct Application(Rc<AppData>);
pub struct AppBuilder(String, ApplicationFlags);
impl AppBuilder {
    pub fn application_id(mut self, id: &str) -> Self {
        self.0 = id.into();
        self
    }
    pub fn flags(mut self, f: ApplicationFlags) -> Self {
        self.1 = f;
        self
    }
    pub fn build(self) -> Application {
        let a = Application(Rc::new(AppData {
            id: self.0,
            flags: self.1,
            actions: SimpleActionGroup::new(),
            accels: RefCell::default(),
            windows: RefCell::default(),
            startup: Signal::default(),
            activate: Signal::default(),
            open: Signal::default(),
            shutdown: Signal::default(),
            startup_id: RefCell::new(None),
            files: RefCell::default(),
            time: Cell::new(0),
        }));
        APP.with(|c| *c.borrow_mut() = Some(a.clone()));
        a
    }
}
thread_local! {
    static APP: RefCell<Option<Application>> = const { RefCell::new(None) };
    static WM: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Başlatma bildirimi kimliğindeki zaman damgası (`…_TIME123`).
fn stamp(id: &str) -> u32 {
    id.rsplit_once("_TIME").and_then(|(_, t)| t.parse().ok()).unwrap_or(0)
}
/// Yeni pencereye başlatma kimliğini yazar.
pub(crate) fn startup_id(win: u32) {
    let Some(a) = Application::current() else { return };
    let id = a.0.startup_id.borrow().clone();
    if let Some(id) = id {
        let x = crate::x11::x();
        x.prop8(win, x.a._NET_STARTUP_ID, x.a.UTF8_STRING, id.as_bytes());
        let t = stamp(&id);
        if t != 0 {
            x.prop32(win, x.a._NET_WM_USER_TIME, AtomEnum::CARDINAL, &[t]);
        }
        glib::idle_add_local_once(startup_done);
    }
}
/// "Başlatılıyor" imlecini bitirir (_NET_STARTUP_INFO).
fn startup_done() {
    let Some(id) = Application::current().and_then(|a| a.0.startup_id.borrow_mut().take()) else { return };
    let x = crate::x11::x();
    let mut msg = format!("remove: ID=\"{}\"", id.replace('\\', "\\\\").replace('"', "\\\"")).into_bytes();
    msg.push(0);
    let mut t = x.a._NET_STARTUP_INFO_BEGIN;
    for c in msg.chunks(20) {
        let mut d = [0u8; 20];
        d[..c.len()].copy_from_slice(c);
        let e = ClientMessageEvent::new(8, x.helper, t, d);
        let _ = x.conn.send_event(false, x.root, EventMask::PROPERTY_CHANGE, e);
        t = x.a._NET_STARTUP_INFO;
    }
    let _ = x.conn.flush();
}
/// Pencereyi öne getirirken kullanılacak zaman: başlatanın damgası ya da son girdi.
pub(crate) fn present_time() -> u32 {
    let t = Application::current().map_or(0, |a| a.0.time.take());
    if t != 0 { t } else { crate::x11::x().time.get() }
}
/// Pencere yöneticisi çalışıyor mu?
pub(crate) fn has_wm() -> bool {
    if let Some(w) = WM.with(|w| w.get()) {
        return w;
    }
    let x = crate::x11::x();
    let on = !x.get32(x.root, x.a._NET_SUPPORTING_WM_CHECK).is_empty();
    WM.with(|w| w.set(Some(on)));
    on
}

/// Kısayolu varsa etkin eylemi çalıştırır.
pub(crate) fn accel_key(root: &Widget, e: &KeyEvent) -> bool {
    if e.sym == 0xffc7 && e.state & 13 == 0 {
        return primary_menu(root);
    }
    let Some(app) = Application::current() else { return false };
    let lower = if (0x41..=0x5a).contains(&e.sym) { e.sym + 32 } else { e.sym };
    let letter = (0x61..=0x7a).contains(&lower);
    let m = e.state & (1 | 4 | 8 | 1 << 26);
    let hit = app
        .0
        .accels
        .borrow()
        .iter()
        // Harf olmayan tuşta Shift, karakterin kendisini üretmek için basılmış olabilir (ör. Ctrl+?).
        .find(|a| a.4 == lower && (a.3 == m || (!letter && lower < 0xff00 && a.3 == m & !1)))
        .map(|a| (a.0.clone(), a.1.clone()));
    let Some((name, target)) = hit else { return false };
    match root.find_action(&name).filter(|a| a.is_enabled()) {
        Some(a) => {
            a.activate(target.as_ref());
            true
        }
        None => false,
    }
}
fn primary_menu(root: &Widget) -> bool {
    fn find(w: &Widget) -> Option<crate::MenuButton> {
        if !w.is_mapped() {
            return None;
        }
        use crate::widget::Cast;
        if let Some(m) = w.downcast_ref::<crate::MenuButton>() {
            if m.is_primary() {
                return Some(m.clone());
            }
        }
        w.kids().iter().find_map(find)
    }
    if let Some(p) = crate::surface::open_popup() {
        let f = p.on_close.borrow().clone();
        if let Some(f) = f {
            f();
        }
        return true;
    }
    match find(root) {
        Some(m) => {
            m.popup();
            true
        }
        None => false,
    }
}
/// Eylemin ilk kısayolunun menüdeki yazılışı.
pub(crate) fn accel_label(action: &str, target: Option<&Variant>) -> Option<String> {
    let app = Application::current()?;
    let v = app.0.accels.borrow();
    v.iter().find(|a| a.0 == action && a.1.as_ref().map(|t| t.print(false)) == target.map(|t| t.print(false))).map(|a| crate::keys::accel_label(&a.2))
}

impl Application {
    pub fn builder() -> AppBuilder {
        AppBuilder(String::new(), ApplicationFlags(0))
    }
    pub fn current() -> Option<Application> {
        APP.try_with(|a| a.borrow().clone()).ok().flatten()
    }
    pub fn connect_startup<F: Fn(&Application) + 'static>(&self, f: F) {
        self.0.startup.add(Rc::new(f));
    }
    pub fn connect_activate<F: Fn(&Application) + 'static>(&self, f: F) {
        self.0.activate.add(Rc::new(f));
    }
    pub fn connect_open<F: Fn(&Application, &[File], &str) + 'static>(&self, f: F) {
        self.0.open.add(Rc::new(f));
    }
    pub fn connect_shutdown<F: Fn(&Application) + 'static>(&self, f: F) {
        self.0.shutdown.add(Rc::new(f));
    }
    pub fn add_action(&self, a: &SimpleAction) {
        self.0.actions.add_action(a);
    }
    pub fn lookup_action(&self, n: &str) -> Option<SimpleAction> {
        self.0.actions.lookup_action(n)
    }
    pub fn activate_action(&self, n: &str, p: Option<&Variant>) {
        self.0.actions.activate_action(n, p);
    }
    pub fn set_accels_for_action(&self, name: &str, accels: &[&str]) {
        let (n, t) = glib::parse_detailed(name);
        let mut v = self.0.accels.borrow_mut();
        v.retain(|a| a.0 != n);
        for a in accels {
            match crate::keys::parse_accel(a) {
                Some((m, k)) => v.push((n.clone(), t.clone(), a.to_string(), m, k)),
                None => eprintln!("ReadAir: anlaşılamayan kısayol: {a}"),
            }
        }
    }
    pub(crate) fn adopt(&self, w: &ApplicationWindow) {
        self.0.windows.borrow_mut().insert(0, w.clone());
        let a = self.clone();
        w.connect_is_active_notify(move |w| {
            if w.is_active() {
                let mut v = a.0.windows.borrow_mut();
                if let Some(i) = v.iter().position(|x| x == w) {
                    let w = v.remove(i);
                    v.insert(0, w);
                }
            }
        });
    }
    pub(crate) fn forget(&self, w: &Widget) {
        let gone: Vec<ApplicationWindow> = {
            let mut v = self.0.windows.borrow_mut();
            let (g, k) = v.drain(..).partition(|x| AsRef::<Widget>::as_ref(x) == w);
            *v = k;
            g
        };
        drop(gone);
        if self.0.windows.borrow().is_empty() {
            glib::quit();
        }
    }
    pub fn windows(&self) -> Vec<ApplicationWindow> {
        self.0.windows.borrow().clone()
    }
    pub fn active_window(&self) -> Option<Window> {
        self.0.windows.borrow().first().map(|w| Window::from_widget(w.as_ref().clone()))
    }
    pub fn quit(&self) {
        glib::quit();
    }

    fn socket(&self) -> Option<PathBuf> {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
        let disp: String = std::env::var("DISPLAY").unwrap_or_default().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        Some(dir.join(format!("{}{disp}.sock", self.0.id)))
    }
    /// Çalışan örnek varsa isteği ona iletir.
    fn forward(&self, files: &[PathBuf], id: &str) -> bool {
        let Some(mut s) = self.socket().and_then(|p| UnixStream::connect(p).ok()) else { return false };
        let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        let mut m = id.as_bytes().to_vec();
        for f in files {
            use std::os::unix::ffi::OsStrExt;
            m.push(0);
            m.extend(f.as_os_str().as_bytes());
        }
        let ok = s.write_all(&m).is_ok() && s.shutdown(std::net::Shutdown::Write).is_ok();
        let mut r = Vec::new();
        ok && s.read_to_end(&mut r).is_ok() && r == b"ok"
    }
    fn listen(&self) -> Option<UnixListener> {
        let p = self.socket()?;
        let _ = std::fs::remove_file(&p);
        let l = UnixListener::bind(&p).ok()?;
        l.set_nonblocking(true).ok()?;
        let (a, l2) = (self.clone(), l.try_clone().ok()?);
        glib::add_fd(
            l.as_raw_fd(),
            Rc::new(move || {
                while let Ok((mut c, _)) = l2.accept() {
                    let _ = c.set_nonblocking(false);
                    let _ = c.set_read_timeout(Some(std::time::Duration::from_secs(1)));
                    let mut m = Vec::new();
                    if c.read_to_end(&mut m).is_err() {
                        continue;
                    }
                    let _ = c.write_all(b"ok");
                    let mut it = m.split(|b| *b == 0);
                    let id = String::from_utf8_lossy(it.next().unwrap_or(b"")).to_string();
                    let files: Vec<PathBuf> = it
                        .map(|f| {
                            use std::os::unix::ffi::OsStrExt;
                            PathBuf::from(std::ffi::OsStr::from_bytes(f))
                        })
                        .collect();
                    a.0.time.set(stamp(&id));
                    *a.0.startup_id.borrow_mut() = Some(id).filter(|i| !i.is_empty());
                    a.dispatch(&files);
                    glib::idle_add_local_once(startup_done);
                }
            }),
        );
        Some(l)
    }
    fn dispatch(&self, files: &[PathBuf]) {
        if files.is_empty() || !self.0.flags.contains(ApplicationFlags::HANDLES_OPEN) {
            for f in self.0.activate.list() {
                f(self);
            }
        } else {
            let v: Vec<File> = files.iter().map(File::for_path).collect();
            for f in self.0.open.list() {
                f(self, &v, "");
            }
        }
    }

    /// Program başlarken açılması istenen dosyalar (yalnız ilk örnek; `startup` içinde bellidir).
    pub fn launch_files(&self) -> Vec<PathBuf> {
        self.0.files.borrow().clone()
    }
    pub fn run(&self) -> ExitCode {
        let cwd = std::env::current_dir().unwrap_or_default();
        let files: Vec<PathBuf> = std::env::args_os()
            .skip(1)
            .filter(|a| a.to_str() != Some("--"))
            .map(|a| match a.to_str().filter(|s| s.starts_with("file://")) {
                Some(u) => crate::x11::parse_uris(u.as_bytes()).pop().unwrap_or_else(|| PathBuf::from(&a)),
                None => cwd.join(&a),
            })
            .collect();
        let id = std::env::var("DESKTOP_STARTUP_ID").unwrap_or_default();
        std::env::remove_var("DESKTOP_STARTUP_ID");
        let unique = !self.0.flags.contains(ApplicationFlags::NON_UNIQUE);
        if unique && self.forward(&files, &id) {
            return ExitCode::SUCCESS;
        }
        if crate::x11::try_x().is_none() {
            return ExitCode::FAILURE;
        }
        *self.0.startup_id.borrow_mut() = Some(id).filter(|i| !i.is_empty());
        let sock = if unique { self.listen() } else { None };
        crate::surface::start();
        crate::settings::load();
        *self.0.files.borrow_mut() = files.clone();
        for f in self.0.startup.list() {
            f(self);
        }
        self.dispatch(&files);
        if !self.0.windows.borrow().is_empty() {
            glib::run();
        }
        if let (Some(_), Some(p)) = (&sock, self.socket()) {
            let _ = std::fs::remove_file(p);
        }
        for w in self.windows() {
            w.destroy();
        }
        for f in self.0.shutdown.list() {
            f(self);
        }
        crate::x11::store_clipboard();
        // İş parçacığı depoları yok edilmeden önce geri çağrılar bırakılır.
        crate::tooltip::hide();
        crate::popover::drop_all();
        crate::dialog::drop_all();
        crate::settings::drop_all();
        glib::drop_sources();
        for s in [&self.0.startup, &self.0.activate, &self.0.shutdown] {
            s.clear();
        }
        self.0.open.clear();
        self.0.actions.clear();
        let a = APP.with(|a| a.borrow_mut().take());
        drop(a);
        ExitCode::SUCCESS
    }
}
