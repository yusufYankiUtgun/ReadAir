//! X11 bağlantısı: atomlar, paylaşımlı bellek tamponu, imleçler, pano, kaydırma aygıtları, XDND.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::rc::Rc;

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::present::ConnectionExt as _;
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xinput::{self, ConnectionExt as _, DeviceId};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE};

use crate::gfx::IRect;

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        WM_PROTOCOLS, WM_DELETE_WINDOW, WM_TAKE_FOCUS, WM_CLIENT_MACHINE, WM_CLIENT_LEADER,
        _NET_WM_PING, _NET_WM_SYNC_REQUEST, _NET_WM_SYNC_REQUEST_COUNTER,
        _NET_WM_NAME, _NET_WM_PID, _NET_WM_ICON_NAME, _NET_WM_STATE, _NET_WM_STATE_FULLSCREEN, _NET_WM_STATE_MAXIMIZED_VERT,
        _NET_WM_STATE_MAXIMIZED_HORZ, _NET_WM_STATE_HIDDEN, _NET_WM_STATE_FOCUSED, _NET_WM_STATE_MODAL,
        _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_NORMAL, _NET_WM_WINDOW_TYPE_POPUP_MENU, _NET_WM_WINDOW_TYPE_TOOLTIP, _NET_WM_WINDOW_TYPE_DND,
        _NET_WM_MOVERESIZE, _NET_WM_USER_TIME, _NET_STARTUP_ID, _NET_ACTIVE_WINDOW, _NET_WORKAREA, _NET_FRAME_WINDOW,
        _NET_STARTUP_INFO, _NET_STARTUP_INFO_BEGIN, _NET_WM_BYPASS_COMPOSITOR, _NET_SUPPORTING_WM_CHECK,
        _GTK_FRAME_EXTENTS, _GTK_EDGE_CONSTRAINTS, _GTK_SHOW_WINDOW_MENU, _MOTIF_WM_HINTS, WM_CHANGE_STATE, _GTK_APPLICATION_ID, _NET_WM_ICON,
        UTF8_STRING, TEXT, TARGETS, MULTIPLE, INCR, CLIPBOARD, PRIMARY, HAFIF_SEL, TIMESTAMP,
        CLIPBOARD_MANAGER, SAVE_TARGETS,
        XdndAware, XdndEnter, XdndPosition, XdndStatus, XdndLeave, XdndDrop, XdndFinished, XdndSelection, XdndTypeList,
        XdndActionCopy, XdndActionMove, XdndActionPrivate,
        URI_LIST: b"text/uri-list", PLAIN_UTF8: b"text/plain;charset=utf-8", PLAIN: b"text/plain",
        _XSETTINGS_SETTINGS, _XSETTINGS_S0, MANAGER,
    }
}

/// Kaydırma eksenleri olan işaretçi aygıtı.
struct ScrollDev {
    touchpad: bool,
    /// (eksen no, dikey mi, artış, son değer ve bir olaydan mı geldiği)
    axes: Vec<(u16, bool, f64, Option<(f64, bool)>)>,
}
impl ScrollDev {
    /// Olaydaki eksen değerlerini işler: kaydırılan (dx, dy), kaydırma ekseni yoksa `None`.
    /// `before`: olay, eksen değerleri sunucuya sorulmadan önce oluşmuş.
    fn advance(&mut self, before: bool, mask: &[u32], values: &[xinput::Fp3232]) -> Option<(f64, f64)> {
        let (mut dx, mut dy, mut any) = (0.0, 0.0, false);
        let mut k = 0;
        for i in 0..mask.len() * 32 {
            if mask[i / 32] >> (i % 32) & 1 == 0 {
                continue;
            }
            let Some(v) = values.get(k).copied().map(fp) else { break };
            k += 1;
            if let Some(a) = self.axes.iter_mut().find(|a| a.0 as usize == i) {
                any = true;
                if let (Some((l, _)), true) = (a.3.filter(|s| s.1 || !before), a.2 != 0.0) {
                    let s = (v - l) / a.2;
                    if a.1 { dy += s } else { dx += s }
                }
                a.3 = Some((v, true));
            }
        }
        any.then_some((dx, dy))
    }
}

struct Shm {
    seg: u32,
    ptr: *mut u32,
    len: usize,
}

pub struct X {
    pub conn: Rc<RustConnection>,
    pub root: u32,
    pub a: Atoms,
    pub depth: u8,
    pub visual: u32,
    pub cmap: u32,
    pub gc: Cell<u32>,
    /// Pencere içi kopyalar için: kopyalanamayan parçayı sunucu bildirir.
    gc_copy: Cell<u32>,
    shm_ok: bool,
    shm: RefCell<Option<Shm>>,
    plain: RefCell<Vec<u32>>,
    pub has_present: bool,
    pub has_sync: bool,
    pub has_shape: bool,
    pub gestures: bool,
    cursor_db: OnceCell<Option<x11rb::cursor::Handle>>,
    cursors: RefCell<HashMap<String, u32>>,
    devs: RefCell<HashMap<u16, ScrollDev>>,
    /// Aygıt listesi değişti; bir sonraki kaydırmada yeniden okunur.
    devs_old: Cell<bool>,
    /// Eksen değerlerinin son sorulduğu isteğin sıra numarası (alt 16 bit).
    seeded: Cell<u16>,
    keymap: RefCell<(u8, u8, Vec<u32>)>,
    pub time: Cell<u32>,
    clip: RefCell<Option<Rc<str>>>,
    prim: RefCell<Option<Rc<str>>>,
    /// Pano sahibi ve seçim okuma için görünmez pencere.
    pub helper: u32,
    paste: RefCell<Vec<(u32, Box<dyn FnOnce(Option<Vec<u8>>)>)>>,
    pub screen: (u16, u16),
}

thread_local! {
    static X11: OnceCell<Option<Rc<X>>> = const { OnceCell::new() };
}
/// Bağlantı; ekran yoksa `None`.
pub fn try_x() -> Option<Rc<X>> {
    X11.with(|x| x.get_or_init(|| X::open().map(Rc::new)).clone())
}
pub fn x() -> Rc<X> {
    try_x().expect("X11 bağlantısı yok")
}

impl X {
    fn open() -> Option<X> {
        let (conn, sn) = RustConnection::connect(None).map_err(|e| eprintln!("ReadAir: X11 ekranına bağlanılamadı: {e}")).ok()?;
        let conn = Rc::new(conn);
        for e in ["MIT-SHM", "XInputExtension", "Present", "SHAPE", "SYNC"] {
            conn.prefetch_extension_information(e_name(e)).ok()?;
        }
        let ck = Atoms::new(&*conn).ok()?;
        let screen = conn.setup().roots[sn].clone();
        let root = screen.root;
        let v32 = screen.allowed_depths.iter().find(|d| d.depth == 32).and_then(|d| d.visuals.iter().find(|v| v.class == VisualClass::TRUE_COLOR)).map(|v| v.visual_id);
        let (depth, visual) = v32.map_or((screen.root_depth, screen.root_visual), |v| (32, v));
        let cmap = conn.generate_id().ok()?;
        conn.create_colormap(ColormapAlloc::NONE, cmap, root, visual).ok()?;
        let helper = conn.generate_id().ok()?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            helper,
            root,
            -10,
            -10,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE).override_redirect(1),
        )
        .ok()?;
        let has = |n: &str| conn.extension_information(e_name(n)).ok().flatten().is_some();
        let shm_v = if has("MIT-SHM") { conn.shm_query_version().ok() } else { None };
        let xi_v = if has("XInputExtension") { conn.xinput_xi_query_version(2, 4).ok() } else { None };
        let pr_v = if has("Present") { conn.present_query_version(1, 0).ok() } else { None };
        let sy_v = if has("SYNC") { x11rb::protocol::sync::ConnectionExt::sync_initialize(&*conn, 3, 1).ok() } else { None };
        let has_shape = has("SHAPE");
        let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let km = conn.get_keyboard_mapping(min, max - min + 1).ok()?;
        let a = ck.reply().ok()?;
        let shm_ok = shm_v.and_then(|c| c.reply().ok()).is_some_and(|r| (r.major_version, r.minor_version) >= (1, 2));
        let xi = xi_v.and_then(|c| c.reply().ok()).map_or((0, 0), |r| (r.major_version, r.minor_version));
        let has_present = pr_v.is_some_and(|c| c.reply().is_ok());
        let has_sync = sy_v.is_some_and(|c| c.reply().is_ok());
        let km = km.reply().ok()?;
        if xi < (2, 0) {
            eprintln!("ReadAir: XInput 2 bulunamadı");
            return None;
        }
        // Ayar yöneticisinin ve kök pencerenin değişimleri.
        let _ = conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE));
        Some(X {
            screen: (screen.width_in_pixels, screen.height_in_pixels),
            conn,
            root,
            a,
            depth,
            visual,
            cmap,
            gc: Cell::new(0),
            gc_copy: Cell::new(0),
            shm_ok,
            shm: RefCell::new(None),
            plain: RefCell::new(Vec::new()),
            has_present,
            has_sync,
            has_shape,
            gestures: xi >= (2, 4),
            cursor_db: OnceCell::new(),
            cursors: RefCell::new(HashMap::new()),
            devs: RefCell::new(HashMap::new()),
            devs_old: Cell::new(false),
            seeded: Cell::new(0),
            keymap: RefCell::new((min, km.keysyms_per_keycode, km.keysyms)),
            time: Cell::new(CURRENT_TIME),
            clip: RefCell::new(None),
            prim: RefCell::new(None),
            helper,
            paste: RefCell::new(Vec::new()),
        })
    }

    /// 32 bit derinlikte pencere.
    pub fn window(&self, w: u32, h: u32, override_redirect: bool) -> u32 {
        let id = self.conn.generate_id().unwrap();
        let aux = CreateWindowAux::new()
            .background_pixmap(NONE)
            .border_pixel(0)
            .colormap(self.cmap)
            .bit_gravity(Gravity::NORTH_WEST)
            .override_redirect(override_redirect as u32)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::STRUCTURE_NOTIFY
                    | EventMask::KEY_PRESS
                    | EventMask::KEY_RELEASE
                    | EventMask::FOCUS_CHANGE
                    | EventMask::PROPERTY_CHANGE,
            );
        let _ = self.conn.create_window(self.depth, id, self.root, 0, 0, w.max(1) as u16, h.max(1) as u16, 0, WindowClass::INPUT_OUTPUT, self.visual, &aux);
        if self.gc.get() == 0 {
            let gc = self.conn.generate_id().unwrap();
            let _ = self.conn.create_gc(gc, id, &CreateGCAux::new().graphics_exposures(0));
            self.gc.set(gc);
            let gc = self.conn.generate_id().unwrap();
            let _ = self.conn.create_gc(gc, id, &CreateGCAux::new().graphics_exposures(1));
            self.gc_copy.set(gc);
        }
        self.select_input(id);
        id
    }
    pub fn pointer_mask(&self) -> u32 {
        use xinput::XIEventMask as M;
        u32::from(M::BUTTON_PRESS) | u32::from(M::BUTTON_RELEASE) | u32::from(M::MOTION) | u32::from(M::ENTER) | u32::from(M::LEAVE)
    }
    fn select_input(&self, id: u32) {
        let mut m = self.pointer_mask();
        if self.gestures {
            // XI 2.4 kıstırma hareketleri: 27, 28, 29.
            m |= 0b111 << 27;
        }
        let _ = self.conn.xinput_xi_select_events(id, &[xinput::EventMask { deviceid: DeviceId::from(1u16), mask: vec![xinput::XIEventMask::from(m)] }]);
    }
    pub fn prop32(&self, w: u32, p: u32, t: impl Into<u32>, v: &[u32]) {
        let _ = self.conn.change_property32(PropMode::REPLACE, w, p, t.into(), v);
    }
    pub fn prop8(&self, w: u32, p: u32, t: impl Into<u32>, v: &[u8]) {
        let _ = self.conn.change_property8(PropMode::REPLACE, w, p, t.into(), v);
    }
    pub fn get32(&self, w: u32, p: u32) -> Vec<u32> {
        self.conn
            .get_property(false, w, p, AtomEnum::ANY, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }
    pub fn get8(&self, w: u32, p: u32) -> Vec<u8> {
        self.conn.get_property(false, w, p, AtomEnum::ANY, 0, 1 << 20).ok().and_then(|c| c.reply().ok()).map(|r| r.value).unwrap_or_default()
    }
    pub fn client_message(&self, to: u32, window: u32, ty: u32, data: [u32; 5], mask: EventMask) {
        let _ = self.conn.send_event(false, to, mask, ClientMessageEvent::new(32, window, ty, data));
    }

    // ------------------------------------------------ tampon

    /// `f` her alanı çizim tamponunda doldurur; sonra (varsa) penceredeki görüntü kaydırılır ve
    /// alanlar üstüne kopyalanır. İstekler tek seferde gider: ekranda yarım kare görünmez.
    /// `shift`: hedef alan ve kaydırma miktarı.
    pub fn present(&self, win: u32, shift: Option<(IRect, i32, i32)>, areas: &[IRect], f: impl Fn(IRect, &mut [u32], usize)) {
        let copy = || {
            if let Some((d, dx, dy)) = shift {
                let _ = self.conn.copy_area(win, win, self.gc_copy.get(), (d.x0 - dx) as i16, (d.y0 - dy) as i16, d.x0 as i16, d.y0 as i16, d.w() as u16, d.h() as u16);
            }
        };
        let n: usize = areas.iter().map(|a| a.area() as usize).sum();
        if n == 0 {
            copy();
            return;
        }
        let parts = |buf: &mut [u32]| {
            buf.fill(0);
            let mut rest = buf;
            for a in areas.iter().filter(|a| !a.is_empty()) {
                let (b, r) = rest.split_at_mut(a.area() as usize);
                f(*a, b, a.w() as usize);
                rest = r;
            }
        };
        if self.shm_ok && self.ensure_shm(n) {
            let s = self.shm.borrow();
            let s = s.as_ref().unwrap();
            // Güvenli: bölüm en az `n` piksel ve sunucu önceki kopyayı bitirdi (aşağıdaki eşitleme).
            let buf = unsafe { std::slice::from_raw_parts_mut(s.ptr, n) };
            parts(buf);
            copy();
            let mut at = 0;
            for a in areas.iter().filter(|a| !a.is_empty()) {
                let (w, h) = (a.w() as u16, a.h() as u16);
                let _ = self.conn.shm_put_image(win, self.gc.get(), w, h, 0, 0, w, h, a.x0 as i16, a.y0 as i16, self.depth, ImageFormat::Z_PIXMAP.into(), false, s.seg, at);
                at += a.area() as u32 * 4;
            }
            // Sunucu tamponu okuyup bitirmeden yeniden yazılmasın.
            if let Ok(c) = self.conn.get_input_focus() {
                let _ = c.reply();
            }
            return;
        }
        let mut b = self.plain.borrow_mut();
        b.resize(n, 0);
        parts(&mut b[..n]);
        copy();
        let mut at = 0;
        for a in areas.iter().filter(|a| !a.is_empty()) {
            let (w, h) = (a.w() as usize, a.h() as usize);
            let b = &b[at..at + w * h];
            at += w * h;
            // İstek boyutu sınırı: şeritler hâlinde.
            let rows = ((self.conn.maximum_request_bytes() - 64) / (w * 4)).clamp(1, h);
            for y in (0..h).step_by(rows) {
                let k = rows.min(h - y);
                let s = &b[y * w..(y + k) * w];
                let bytes = unsafe { std::slice::from_raw_parts(s.as_ptr() as *const u8, s.len() * 4) };
                let _ = self.conn.put_image(ImageFormat::Z_PIXMAP, win, self.gc.get(), w as u16, k as u16, a.x0 as i16, (a.y0 as usize + y) as i16, 0, self.depth, bytes);
            }
        }
    }
    fn ensure_shm(&self, n: usize) -> bool {
        if self.shm.borrow().as_ref().is_some_and(|s| s.len >= n) {
            return true;
        }
        self.free_buffer();
        let bytes = (n * 4).next_multiple_of(4096);
        unsafe {
            let fd = libc::memfd_create(c"hafif".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return false;
            }
            let fd = OwnedFd::from_raw_fd(fd);
            if libc::ftruncate(fd.as_raw_fd(), bytes as i64) != 0 {
                return false;
            }
            let p = libc::mmap(std::ptr::null_mut(), bytes, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0);
            if p == libc::MAP_FAILED {
                return false;
            }
            let Ok(seg) = self.conn.generate_id() else { return false };
            if self.conn.shm_attach_fd(seg, fd, false).ok().is_none_or(|c| c.check().is_err()) {
                libc::munmap(p, bytes);
                return false;
            }
            *self.shm.borrow_mut() = Some(Shm { seg, ptr: p as *mut u32, len: bytes / 4 });
        }
        true
    }
    /// Boşta çizim belleği tutulmaz.
    pub fn free_buffer(&self) {
        if let Some(s) = self.shm.borrow_mut().take() {
            let _ = self.conn.shm_detach(s.seg);
            let _ = self.conn.flush();
            unsafe { libc::munmap(s.ptr as *mut libc::c_void, s.len * 4) };
        }
        *self.plain.borrow_mut() = Vec::new();
    }

    // ------------------------------------------------ imleç

    pub fn cursor(&self, name: &str) -> u32 {
        if let Some(c) = self.cursors.borrow().get(name) {
            return *c;
        }
        let c = if name == "none" {
            let p = self.conn.generate_id().unwrap();
            let _ = self.conn.create_pixmap(1, p, self.root, 1, 1);
            let c = self.conn.generate_id().unwrap();
            let _ = self.conn.create_cursor(c, p, p, 0, 0, 0, 0, 0, 0, 0, 0);
            c
        } else {
            let db = self.cursor_db.get_or_init(|| {
                let rdb = x11rb::resource_manager::new_from_default(&*self.conn).ok()?;
                x11rb::cursor::Handle::new(&*self.conn, 0, &rdb).ok()?.reply().ok()
            });
            // CSS adı temada yoksa X'in eski adları denenir.
            let alt: &[&str] = match name {
                "default" => &["default", "left_ptr"],
                "pointer" => &["pointer", "hand2"],
                "text" => &["text", "xterm"],
                "grab" => &["grab", "openhand", "hand1"],
                "grabbing" => &["grabbing", "closedhand", "fleur"],
                "all-scroll" => &["all-scroll", "fleur"],
                "col-resize" => &["col-resize", "sb_h_double_arrow"],
                n => &[n][..0],
            };
            let names: Vec<&str> = if alt.is_empty() { vec![name] } else { alt.to_vec() };
            db.as_ref().and_then(|d| names.iter().find_map(|n| d.load_cursor(&*self.conn, n).ok().filter(|c| *c != 0))).unwrap_or(NONE)
        };
        self.cursors.borrow_mut().insert(name.to_string(), c);
        c
    }
    pub fn set_cursor(&self, win: u32, name: &str) {
        let c = self.cursor(name);
        let _ = self.conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().cursor(c));
    }

    // ------------------------------------------------ klavye

    pub fn reload_keymap(&self) {
        let (min, max) = (self.conn.setup().min_keycode, self.conn.setup().max_keycode);
        if let Some(r) = self.conn.get_keyboard_mapping(min, max - min + 1).ok().and_then(|c| c.reply().ok()) {
            *self.keymap.borrow_mut() = (min, r.keysyms_per_keycode, r.keysyms);
        }
    }
    /// Tuş kodu ve durumdan keysym (grup, AltGr, Shift, Caps ve Num kilidi).
    pub fn keysym(&self, code: u8, state: u32) -> u32 {
        let km = self.keymap.borrow();
        let per = km.1 as usize;
        let i = (code - km.0) as usize * per;
        let get = |k: usize| km.2.get(i + k).copied().filter(|_| k < per).unwrap_or(0);
        let shift = state & 1 != 0;
        let caps = state & 2 != 0;
        let num = state & 16 != 0;
        let altgr = state & 128 != 0;
        let group = (state >> 13 & 3) as usize;
        // Çekirdek eşlem: grup 1 (0,1), grup 2 (2,3), grup 1 AltGr (4,5), grup 2 AltGr (6,7).
        let mut base = if group == 1 && per > 3 && get(2) != 0 { 2 } else { 0 };
        if altgr && per > 5 && get(4 + base) != 0 {
            base += 4;
        }
        let (a, b) = (get(base), get(base + 1));
        let b = if b == 0 { a } else { b };
        if (0xff80..=0xffbd).contains(&b) {
            return if num != shift { b } else { a };
        }
        let mut s = if shift { b } else { a };
        if caps {
            // Caps yalnız harflerde: karşı düzey aynı harfin büyük/küçüğü ise yer değiştirir.
            let (ca, cb) = (crate::keys::unicode(a), crate::keys::unicode(b));
            if let (Some(ca), Some(_)) = (ca, cb) {
                if ca.is_alphabetic() {
                    s = if shift { a } else { b };
                }
            }
        }
        s
    }

    // ------------------------------------------------ kaydırma

    /// `keep`: tanınan aygıtların izlenen eksen değerleri korunur. Sunucunun değeri kuyruktaki henüz
    /// işlenmemiş kaydırmaları da içerir; hemen başlangıç sayılırsa o adımlar kaybolur.
    fn load_devices(&self, keep: bool) {
        let mut m = HashMap::new();
        let query = self.conn.xinput_xi_query_device(0u16).ok();
        self.seeded.set(query.as_ref().map_or(0, |c| c.sequence_number() as u16));
        if let Some(r) = query.and_then(|c| c.reply().ok()) {
            let tap = self.conn.intern_atom(true, b"libinput Tapping Enabled").ok().and_then(|c| c.reply().ok()).map_or(0, |r| r.atom);
            for d in r.infos {
                let mut axes = Vec::new();
                let mut vals = HashMap::new();
                for c in &d.classes {
                    match &c.data {
                        xinput::DeviceClassData::Scroll(s) => {
                            axes.push((s.number, s.scroll_type == xinput::ScrollType::VERTICAL, fp(s.increment), None));
                        }
                        xinput::DeviceClassData::Valuator(v) => {
                            vals.insert(v.number, fp(v.value));
                        }
                        _ => {}
                    }
                }
                if axes.is_empty() {
                    continue;
                }
                let devs = self.devs.borrow();
                let old = devs.get(&d.deviceid).filter(|_| keep);
                for a in &mut axes {
                    let seen = old.and_then(|o| o.axes.iter().find(|x| (x.0, x.1, x.2) == (a.0, a.1, a.2))).and_then(|x| x.3);
                    a.3 = seen.map(|s| (s.0, true)).or_else(|| vals.get(&a.0).map(|v| (*v, false)));
                }
                drop(devs);
                let name = String::from_utf8_lossy(&d.name).to_ascii_lowercase();
                let mut touchpad = ["touchpad", "trackpad", "synaptics", "glidepoint"].iter().any(|n| name.contains(n));
                if !touchpad && tap != 0 {
                    touchpad = self.conn.xinput_xi_list_properties(d.deviceid).ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.properties.contains(&tap));
                }
                m.insert(d.deviceid, ScrollDev { touchpad, axes });
            }
        }
        *self.devs.borrow_mut() = m;
    }
    pub fn devices_changed(&self) {
        self.devs_old.set(true);
    }
    /// Son bilinen eksen değerlerini sunucudan tazeler (işaretçi pencereye yeni girdiğinde).
    pub fn seed_scroll(&self) {
        self.load_devices(false);
    }
    /// Hareket olayındaki kaydırma: (dx, dy, dokunmatik mi). Kaydırma yoksa `None`. `seq`: olayın sıra numarası.
    pub fn scroll_of(&self, source: u16, seq: u16, mask: &[u32], values: &[xinput::Fp3232]) -> Option<(f64, f64, bool)> {
        if self.devs_old.replace(false) || self.devs.borrow().is_empty() {
            self.load_devices(true);
        }
        // Sunucuya sorulmadan önce oluşmuş olay: sorulan değer bunun da ötesindedir, başlangıç olamaz.
        let before = (seq.wrapping_sub(self.seeded.get()) as i16) < 0;
        let mut devs = self.devs.borrow_mut();
        let d = devs.get_mut(&source)?;
        d.advance(before, mask, values).map(|(dx, dy)| (dx, dy, d.touchpad))
    }

    // ------------------------------------------------ pano

    fn own(&self, sel: u32, slot: &RefCell<Option<Rc<str>>>, t: &str) {
        *slot.borrow_mut() = Some(t.into());
        let _ = self.conn.set_selection_owner(self.helper, sel, self.time.get());
        let _ = self.conn.flush();
    }
    pub fn selection_request(&self, e: &SelectionRequestEvent) {
        let t = if e.selection == self.a.CLIPBOARD { self.clip.borrow().clone() } else { self.prim.borrow().clone() };
        let mut prop = if e.property == NONE { e.target } else { e.property };
        match t {
            Some(_) if e.target == self.a.TARGETS => {
                self.prop32(e.requestor, prop, AtomEnum::ATOM, &[self.a.TARGETS, self.a.UTF8_STRING, self.a.TEXT, self.a.PLAIN_UTF8, self.a.PLAIN, AtomEnum::STRING.into()]);
            }
            Some(t) if [self.a.UTF8_STRING, self.a.TEXT, self.a.PLAIN_UTF8, self.a.PLAIN, AtomEnum::STRING.into()].contains(&e.target) => {
                let ty = if e.target == self.a.TEXT { self.a.UTF8_STRING } else { e.target };
                self.prop8(e.requestor, prop, ty, t.as_bytes());
            }
            _ => prop = NONE,
        }
        let ev = SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: e.time, requestor: e.requestor, selection: e.selection, target: e.target, property: prop };
        let _ = self.conn.send_event(false, e.requestor, EventMask::NO_EVENT, ev);
    }
    pub fn selection_clear(&self, sel: u32) {
        if sel == self.a.CLIPBOARD {
            *self.clip.borrow_mut() = None;
        } else if sel == self.a.PRIMARY {
            *self.prim.borrow_mut() = None;
        }
    }
    /// Seçimi okur; yanıt gelince `f` çağrılır.
    pub fn convert(&self, sel: u32, target: u32, f: impl FnOnce(Option<Vec<u8>>) + 'static) {
        self.paste.borrow_mut().push((sel, Box::new(f)));
        let _ = self.conn.convert_selection(self.helper, sel, target, self.a.HAFIF_SEL, self.time.get());
        let _ = self.conn.flush();
    }
    pub fn selection_notify(&self, e: &SelectionNotifyEvent) {
        let f = {
            let mut p = self.paste.borrow_mut();
            p.iter().position(|p| p.0 == e.selection).map(|i| p.remove(i).1)
        };
        let Some(f) = f else { return };
        if e.property == NONE {
            f(None);
            return;
        }
        let d = self.get8(self.helper, e.property);
        let _ = self.conn.delete_property(self.helper, e.property);
        f(Some(d));
    }
    /// Pencerenin kök koordinatlarındaki yeri.
    pub fn root_pos(&self, win: u32) -> (i32, i32) {
        self.conn.translate_coordinates(win, self.root, 0, 0).ok().and_then(|c| c.reply().ok()).map_or((0, 0), |r| (r.dst_x as i32, r.dst_y as i32))
    }
}

fn e_name(e: &str) -> &'static str {
    match e {
        "MIT-SHM" => "MIT-SHM",
        "XInputExtension" => "XInputExtension",
        "Present" => "Present",
        "SHAPE" => "SHAPE",
        _ => "SYNC",
    }
}
pub fn fp(v: xinput::Fp3232) -> f64 {
    v.integral as f64 + v.frac as f64 / 4294967296.0
}

pub fn set_clipboard(t: &str) {
    if let Some(x) = try_x() {
        x.own(x.a.CLIPBOARD, &x.clip, t);
    }
}
pub fn set_primary(t: &str) {
    if let Some(x) = try_x() {
        x.own(x.a.PRIMARY, &x.prim, t);
    }
}
/// Panodaki (ya da birincil seçimdeki) metni okur.
pub fn read_text(primary: bool, f: impl FnOnce(String) + 'static) {
    let Some(x) = try_x() else { return };
    // Kendi panomuz: sunucuya gitmeden.
    let own = if primary { x.prim.borrow().clone() } else { x.clip.borrow().clone() };
    if let Some(t) = own {
        f(t.to_string());
        return;
    }
    let sel = if primary { x.a.PRIMARY } else { x.a.CLIPBOARD };
    x.convert(sel, x.a.UTF8_STRING, move |d| {
        if let Some(t) = d.and_then(|d| String::from_utf8(d).ok()) {
            f(t);
        }
    });
}
/// `text/uri-list` içeriğindeki yerel dosyalar.
pub fn parse_uris(d: &[u8]) -> Vec<PathBuf> {
    String::from_utf8_lossy(d)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.trim().strip_prefix("file://"))
        .map(|p| p.find('/').map_or(p, |i| &p[i..]))
        .filter_map(|p| crate::glib::Uri::unescape_string(p, None))
        .map(PathBuf::from)
        .collect()
}
/// Kapanırken panoyu masaüstünün pano yöneticisine devreder (kopyalanan metin kaybolmasın).
pub fn store_clipboard() {
    let Some(x) = try_x() else { return };
    if x.clip.borrow().is_none() {
        return;
    }
    let owner = x.conn.get_selection_owner(x.a.CLIPBOARD_MANAGER).ok().and_then(|c| c.reply().ok()).map_or(NONE, |r| r.owner);
    if owner == NONE {
        return;
    }
    let _ = x.conn.convert_selection(x.helper, x.a.CLIPBOARD_MANAGER, x.a.SAVE_TARGETS, x.a.HAFIF_SEL, x.time.get());
    let _ = x.conn.flush();
    let end = std::time::Instant::now() + std::time::Duration::from_millis(500);
    while std::time::Instant::now() < end {
        match x.conn.poll_for_event() {
            Ok(Some(Event::SelectionRequest(e))) => {
                x.selection_request(&e);
                let _ = x.conn.flush();
            }
            Ok(Some(Event::SelectionNotify(e))) if e.selection == x.a.CLIPBOARD_MANAGER => return,
            Ok(Some(_)) => {}
            _ => std::thread::sleep(std::time::Duration::from_millis(2)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sunucudan okunan başlangıç değeri kuyrukta bekleyen adımları yutmaz ve geri sıçratmaz.
    #[test]
    fn queued_scroll_steps_survive_a_late_query() {
        let at = |v: i32| [xinput::Fp3232 { integral: v, frac: 0 }];
        let mut d = ScrollDev { touchpad: false, axes: vec![(3, true, 15.0, Some((600.0, false)))] };
        // Sorulduğunda sunucu 600'deydi; 585'lik olay ondan eski, sonrakiler sırayla.
        let steps: Vec<f64> = [(true, 585), (true, 600), (false, 615), (false, 600)].iter().map(|(b, v)| d.advance(*b, &[1 << 3], &at(*v)).unwrap().1).collect();
        assert_eq!(steps, [0.0, 1.0, 1.0, -1.0]);
        // Liste yenilenirken izlenen değer korunduysa eski olay da eksiksiz sayılır.
        d.axes[0].3 = Some((600.0, true));
        assert_eq!(d.advance(true, &[1 << 3], &at(615)), Some((0.0, 1.0)));
        assert_eq!(d.advance(false, &[1], &at(4)), None);
    }
}
