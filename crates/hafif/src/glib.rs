//! glib karşılığı: olay döngüsü, zamanlayıcılar, yerel future'lar, Variant, tarih ve dizinler.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

pub type GString = String;
pub use std::process::ExitCode;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ControlFlow {
    Continue,
    Break,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Propagation {
    Stop,
    Proceed,
}

#[derive(Debug, Clone)]
pub struct Error(pub String);
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
#[derive(Debug, Clone)]
pub struct BoolError(pub String);
impl std::fmt::Display for BoolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

// ---------------------------------------------------------------- olay döngüsü

struct Timer {
    id: u64,
    due: Instant,
    every: Duration,
    f: Box<dyn FnMut() -> ControlFlow>,
}

type FdHandler = (RawFd, Rc<dyn Fn()>);

#[derive(Default)]
struct Loop {
    next: Cell<u64>,
    timers: RefCell<Vec<Timer>>,
    /// Çalışırken kaldırılan zamanlayıcılar geri konmasın.
    removed: RefCell<Vec<u64>>,
    running: Cell<u64>,
    idles: RefCell<VecDeque<(u64, Box<dyn FnOnce()>)>>,
    fds: RefCell<Vec<FdHandler>>,
    tasks: RefCell<HashMap<u64, Pin<Box<dyn Future<Output = ()>>>>>,
    quit: Cell<bool>,
    /// Her turda, olaylardan sonra çalışan çizim adımı; bir sonraki kareye kalan süreyi döndürür.
    frame: RefCell<Option<Rc<dyn Fn() -> Option<Duration>>>>,
    /// Beklemeden önce X tamponundaki olayları işleyen adım (fd okunabilir görünmeyebilir).
    prepare: RefCell<Option<Rc<dyn Fn() -> bool>>>,
}

struct Shared {
    fd: RawFd,
    ready: Mutex<Vec<u64>>,
}
struct TaskWaker {
    id: u64,
    shared: Arc<Shared>,
}
impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.shared.ready.lock().unwrap().push(self.id);
        let one: u64 = 1;
        unsafe { libc::write(self.shared.fd, &one as *const u64 as *const libc::c_void, 8) };
    }
}

thread_local! {
    static LOOP: Loop = Loop::default();
    static SHARED: Arc<Shared> = Arc::new(Shared {
        fd: unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) },
        ready: Mutex::new(Vec::new()),
    });
}

fn next_id() -> u64 {
    LOOP.with(|l| {
        l.next.set(l.next.get() + 1);
        l.next.get()
    })
}

#[derive(Debug, PartialEq, Eq)]
pub struct SourceId(u64);
impl SourceId {
    pub fn remove(self) {
        // Yok edilirken (iş parçacığı kapanışı) çağrılabilir.
        let _ = LOOP.try_with(|l| {
            let dead = {
                let mut t = l.timers.borrow_mut();
                t.iter().position(|t| t.id == self.0).map(|i| t.swap_remove(i))
            };
            drop(dead);
            let dead = {
                let mut q = l.idles.borrow_mut();
                q.iter().position(|(id, _)| *id == self.0).and_then(|i| q.remove(i))
            };
            drop(dead);
            if l.running.get() == self.0 {
                l.removed.borrow_mut().push(self.0);
            }
        });
    }
}

pub fn timeout_add_local<F: FnMut() -> ControlFlow + 'static>(every: Duration, f: F) -> SourceId {
    let id = next_id();
    LOOP.with(|l| l.timers.borrow_mut().push(Timer { id, due: Instant::now() + every, every, f: Box::new(f) }));
    SourceId(id)
}
pub fn timeout_add_local_once<F: FnOnce() + 'static>(after: Duration, f: F) -> SourceId {
    let mut f = Some(f);
    timeout_add_local(after, move || {
        if let Some(f) = f.take() {
            f();
        }
        ControlFlow::Break
    })
}
pub fn timeout_add_seconds_local_once<F: FnOnce() + 'static>(secs: u32, f: F) -> SourceId {
    timeout_add_local_once(Duration::from_secs(secs as u64), f)
}
pub fn idle_add_local_once<F: FnOnce() + 'static>(f: F) -> SourceId {
    let id = next_id();
    LOOP.with(|l| l.idles.borrow_mut().push_back((id, Box::new(f))));
    SourceId(id)
}
pub fn spawn_future_local<F: Future<Output = ()> + 'static>(f: F) {
    let id = next_id();
    LOOP.with(|l| l.tasks.borrow_mut().insert(id, Box::pin(f)));
    SHARED.with(|s| s.ready.lock().unwrap().push(id));
}

pub struct MainContext;
impl MainContext {
    pub fn default() -> Self {
        MainContext
    }
}

pub(crate) fn set_frame_hook(f: Rc<dyn Fn() -> Option<Duration>>, prepare: Rc<dyn Fn() -> bool>) {
    LOOP.with(|l| {
        *l.frame.borrow_mut() = Some(f);
        *l.prepare.borrow_mut() = Some(prepare);
    });
}
pub(crate) fn add_fd(fd: RawFd, f: Rc<dyn Fn()>) {
    LOOP.with(|l| l.fds.borrow_mut().push((fd, f)));
}
pub(crate) fn remove_fd(fd: RawFd) {
    let _ = LOOP.try_with(|l| l.fds.borrow_mut().retain(|f| f.0 != fd));
}
pub(crate) fn quit() {
    LOOP.with(|l| l.quit.set(true));
}

fn run_timers() {
    LOOP.with(|l| {
        let now = Instant::now();
        loop {
            // Vadesi gelenlerden en eskisi; geri çağrı listeyi değiştirebilir.
            let t = {
                let mut ts = l.timers.borrow_mut();
                let i = ts.iter().enumerate().filter(|(_, t)| t.due <= now).min_by_key(|(_, t)| (t.due, t.id)).map(|(i, _)| i);
                match i {
                    Some(i) => ts.swap_remove(i),
                    None => break,
                }
            };
            let mut t = t;
            let prev = l.running.replace(t.id);
            let r = (t.f)();
            l.running.set(prev);
            let gone = {
                let mut rm = l.removed.borrow_mut();
                let had = rm.contains(&t.id);
                rm.retain(|x| *x != t.id);
                had
            };
            if r == ControlFlow::Continue && !gone {
                t.due = (t.due + t.every).max(now + Duration::from_micros(1));
                l.timers.borrow_mut().push(t);
            }
        }
    });
}

fn run_tasks() -> bool {
    let ready: Vec<u64> = SHARED.with(|s| std::mem::take(&mut *s.ready.lock().unwrap()));
    let any = !ready.is_empty();
    for id in ready {
        let Some(mut f) = LOOP.with(|l| l.tasks.borrow_mut().remove(&id)) else { continue };
        let waker: Waker = SHARED.with(|s| Arc::new(TaskWaker { id, shared: s.clone() }).into());
        if let Poll::Pending = f.as_mut().poll(&mut Context::from_waker(&waker)) {
            LOOP.with(|l| l.tasks.borrow_mut().insert(id, f));
        }
    }
    any
}

/// Tek tur; `block` false ise beklemez.
pub(crate) fn iterate(block: bool) {
    let prepare = LOOP.with(|l| l.prepare.borrow().clone());
    let mut busy = prepare.as_ref().is_some_and(|p| p());
    run_timers();
    busy |= run_tasks();
    let frame = LOOP.with(|l| l.frame.borrow().clone());
    let mut wait: Option<Duration> = frame.and_then(|f| f());
    // Çizim sırasında sunucudan olay okunmuş olabilir.
    busy |= prepare.as_ref().is_some_and(|p| p());
    if LOOP.with(|l| l.quit.get()) {
        return;
    }
    if !busy {
        // Boş zaman işleri: bu ana kadar kuyruğa girenler bir kez.
        let n = LOOP.with(|l| l.idles.borrow().len());
        for _ in 0..n {
            let Some((_, f)) = LOOP.with(|l| l.idles.borrow_mut().pop_front()) else { break };
            f();
        }
        if n > 0 {
            busy = true;
        }
    }
    let now = Instant::now();
    let timer = LOOP.with(|l| l.timers.borrow().iter().map(|t| t.due.saturating_duration_since(now)).min());
    if let Some(t) = timer {
        wait = Some(wait.map_or(t, |w| w.min(t)));
    }
    if busy || !block || SHARED.with(|s| !s.ready.lock().unwrap().is_empty()) {
        wait = Some(Duration::ZERO);
    }
    let evfd = SHARED.with(|s| s.fd);
    let fds: Vec<FdHandler> = LOOP.with(|l| l.fds.borrow().clone());
    let mut p: Vec<libc::pollfd> = Vec::with_capacity(fds.len() + 1);
    p.push(libc::pollfd { fd: evfd, events: libc::POLLIN, revents: 0 });
    p.extend(fds.iter().map(|f| libc::pollfd { fd: f.0, events: libc::POLLIN, revents: 0 }));
    let ts = wait.map(|w| libc::timespec { tv_sec: w.as_secs() as _, tv_nsec: w.subsec_nanos() as _ });
    let r = unsafe { libc::ppoll(p.as_mut_ptr(), p.len() as _, ts.as_ref().map_or(std::ptr::null(), |t| t), std::ptr::null()) };
    if r > 0 {
        if p[0].revents != 0 {
            let mut b = 0u64;
            unsafe { libc::read(evfd, &mut b as *mut u64 as *mut libc::c_void, 8) };
        }
        for (i, f) in fds.iter().enumerate() {
            if p[i + 1].revents != 0 {
                (f.1)();
            }
        }
    }
}

pub(crate) fn run() {
    while !LOOP.with(|l| l.quit.get()) {
        iterate(true);
    }
}

/// Döngüye bağlı her şeyi bırakır (program kapanışında, iş parçacığı deposu yaşarken).
pub(crate) fn drop_sources() {
    LOOP.with(|l| {
        let t = std::mem::take(&mut *l.timers.borrow_mut());
        drop(t);
        let t = std::mem::take(&mut *l.idles.borrow_mut());
        drop(t);
        let t = std::mem::take(&mut *l.tasks.borrow_mut());
        drop(t);
        let t = std::mem::take(&mut *l.fds.borrow_mut());
        drop(t);
        *l.frame.borrow_mut() = None;
        *l.prepare.borrow_mut() = None;
    });
}

// ---------------------------------------------------------------- sinyaller

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct SignalHandlerId(pub(crate) u64);

/// Bir sinyalin işleyicileri. Yayın sırasında liste değişebilir.
pub struct Signal<F: ?Sized>(RefCell<Vec<(u64, Rc<F>)>>);
impl<F: ?Sized> Default for Signal<F> {
    fn default() -> Self {
        Signal(RefCell::new(Vec::new()))
    }
}
impl<F: ?Sized> Signal<F> {
    pub fn add(&self, f: Rc<F>) -> SignalHandlerId {
        let id = next_id();
        self.0.borrow_mut().push((id, f));
        SignalHandlerId(id)
    }
    pub fn remove(&self, id: &SignalHandlerId) -> bool {
        let dead = {
            let mut v = self.0.borrow_mut();
            v.iter().position(|h| h.0 == id.0).map(|i| v.remove(i))
        };
        dead.is_some()
    }
    pub fn list(&self) -> Vec<Rc<F>> {
        self.0.borrow().iter().map(|h| h.1.clone()).collect()
    }
    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }
    pub fn clear(&self) {
        let dead = std::mem::take(&mut *self.0.borrow_mut());
        drop(dead);
    }
}

// ---------------------------------------------------------------- Variant

#[derive(Clone, Debug, PartialEq)]
pub enum Variant {
    Str(String),
    Bool(bool),
    Int(i64),
    Double(f64),
    Tuple(Vec<Variant>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VariantTy(pub &'static str);
impl VariantTy {
    pub const STRING: &'static VariantTy = &VariantTy("s");
    pub const BOOLEAN: &'static VariantTy = &VariantTy("b");
    pub fn new(s: &'static str) -> Result<&'static VariantTy, BoolError> {
        match s {
            "s" => Ok(Self::STRING),
            "b" => Ok(Self::BOOLEAN),
            "(ss)" => Ok(&VariantTy("(ss)")),
            "i" => Ok(&VariantTy("i")),
            "d" => Ok(&VariantTy("d")),
            _ => Err(BoolError(format!("bilinmeyen tür: {s}"))),
        }
    }
}

pub trait FromVariant: Sized {
    fn from_variant(v: &Variant) -> Option<Self>;
}
pub trait ToVariant {
    fn to_variant(&self) -> Variant;
}
impl FromVariant for String {
    fn from_variant(v: &Variant) -> Option<Self> {
        if let Variant::Str(s) = v { Some(s.clone()) } else { None }
    }
}
impl FromVariant for bool {
    fn from_variant(v: &Variant) -> Option<Self> {
        if let Variant::Bool(b) = v { Some(*b) } else { None }
    }
}
impl FromVariant for i32 {
    fn from_variant(v: &Variant) -> Option<Self> {
        if let Variant::Int(b) = v { Some(*b as i32) } else { None }
    }
}
impl FromVariant for f64 {
    fn from_variant(v: &Variant) -> Option<Self> {
        if let Variant::Double(b) = v { Some(*b) } else { None }
    }
}
impl<A: FromVariant, B: FromVariant> FromVariant for (A, B) {
    fn from_variant(v: &Variant) -> Option<Self> {
        let Variant::Tuple(t) = v else { return None };
        (t.len() == 2).then(|| Some((A::from_variant(&t[0])?, B::from_variant(&t[1])?)))?
    }
}
impl ToVariant for str {
    fn to_variant(&self) -> Variant {
        Variant::Str(self.to_string())
    }
}
impl ToVariant for String {
    fn to_variant(&self) -> Variant {
        Variant::Str(self.clone())
    }
}
impl<T: ToVariant + ?Sized> ToVariant for &T {
    fn to_variant(&self) -> Variant {
        (**self).to_variant()
    }
}
impl ToVariant for bool {
    fn to_variant(&self) -> Variant {
        Variant::Bool(*self)
    }
}
impl ToVariant for i32 {
    fn to_variant(&self) -> Variant {
        Variant::Int(*self as i64)
    }
}
impl ToVariant for f64 {
    fn to_variant(&self) -> Variant {
        Variant::Double(*self)
    }
}
impl<A: ToVariant, B: ToVariant> ToVariant for (A, B) {
    fn to_variant(&self) -> Variant {
        Variant::Tuple(vec![self.0.to_variant(), self.1.to_variant()])
    }
}
impl Variant {
    pub fn get<T: FromVariant>(&self) -> Option<T> {
        T::from_variant(self)
    }
    pub fn str(&self) -> Option<&str> {
        if let Variant::Str(s) = self { Some(s) } else { None }
    }
    /// Metin biçimi; `parse` ile geri okunur.
    pub fn print(&self, _annotate: bool) -> String {
        match self {
            Variant::Str(s) => {
                let mut o = String::with_capacity(s.len() + 2);
                o.push('\'');
                for c in s.chars() {
                    match c {
                        '\'' | '\\' => {
                            o.push('\\');
                            o.push(c);
                        }
                        '\n' => o.push_str("\\n"),
                        '\t' => o.push_str("\\t"),
                        c => o.push(c),
                    }
                }
                o.push('\'');
                o
            }
            Variant::Bool(b) => b.to_string(),
            Variant::Int(i) => i.to_string(),
            Variant::Double(d) => format!("{d:?}"),
            Variant::Tuple(t) => format!("({})", t.iter().map(|v| v.print(true)).collect::<Vec<_>>().join(", ")),
        }
    }
    pub fn parse(s: &str) -> Option<Variant> {
        let b: Vec<char> = s.chars().collect();
        let mut i = 0;
        let v = Self::parse_at(&b, &mut i)?;
        while i < b.len() && b[i].is_whitespace() {
            i += 1;
        }
        (i == b.len()).then_some(v)
    }
    fn parse_at(b: &[char], i: &mut usize) -> Option<Variant> {
        while *i < b.len() && b[*i].is_whitespace() {
            *i += 1;
        }
        match *b.get(*i)? {
            q @ ('\'' | '"') => {
                *i += 1;
                let mut o = String::new();
                while *b.get(*i)? != q {
                    if b[*i] == '\\' {
                        *i += 1;
                        o.push(match *b.get(*i)? {
                            'n' => '\n',
                            't' => '\t',
                            c => c,
                        });
                    } else {
                        o.push(b[*i]);
                    }
                    *i += 1;
                }
                *i += 1;
                Some(Variant::Str(o))
            }
            '(' => {
                *i += 1;
                let mut v = Vec::new();
                loop {
                    while b.get(*i).is_some_and(|c| c.is_whitespace() || *c == ',') {
                        *i += 1;
                    }
                    if *b.get(*i)? == ')' {
                        *i += 1;
                        return Some(Variant::Tuple(v));
                    }
                    v.push(Self::parse_at(b, i)?);
                }
            }
            _ => {
                let st = *i;
                while b.get(*i).is_some_and(|c| !matches!(c, ',' | ')') && !c.is_whitespace()) {
                    *i += 1;
                }
                let w: String = b[st..*i].iter().collect();
                match w.as_str() {
                    "true" => Some(Variant::Bool(true)),
                    "false" => Some(Variant::Bool(false)),
                    w => w.parse::<i64>().map(Variant::Int).or_else(|_| w.parse::<f64>().map(Variant::Double)).ok(),
                }
            }
        }
    }
}

/// `"grup.ad"`, `"grup.ad::metin"` ya da `"grup.ad(<değer>)"` biçimindeki ayrıntılı eylem adı.
pub(crate) fn parse_detailed(s: &str) -> (String, Option<Variant>) {
    if let Some((n, t)) = s.split_once("::") {
        if !n.contains('(') {
            return (n.to_string(), Some(Variant::Str(t.to_string())));
        }
    }
    if let (Some(o), true) = (s.find('('), s.ends_with(')')) {
        let inner = &s[o + 1..s.len() - 1];
        let v = Variant::parse(inner).or_else(|| Variant::parse(&s[o..]));
        return (s[..o].to_string(), v);
    }
    (s.to_string(), None)
}

/// Sürükle-bırak ve pano içerik türleri.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Type {
    INVALID,
    STRING,
    FILES,
}
#[derive(Clone, Debug)]
pub enum Value {
    Str(String),
    Files(Vec<PathBuf>),
}
pub trait FromValue: Sized {
    fn from_value(v: &Value) -> Option<Self>;
}
impl FromValue for String {
    fn from_value(v: &Value) -> Option<Self> {
        if let Value::Str(s) = v { Some(s.clone()) } else { None }
    }
}
impl Value {
    pub fn get<T: FromValue>(&self) -> Result<T, BoolError> {
        T::from_value(self).ok_or_else(|| BoolError("tür uyuşmuyor".into()))
    }
}
pub trait ToValue {
    fn to_value(&self) -> Value;
}
impl ToValue for str {
    fn to_value(&self) -> Value {
        Value::Str(self.to_string())
    }
}
impl ToValue for String {
    fn to_value(&self) -> Value {
        Value::Str(self.clone())
    }
}
impl<T: ToValue + ?Sized> ToValue for &T {
    fn to_value(&self) -> Value {
        (**self).to_value()
    }
}

#[derive(Clone)]
pub struct Bytes(pub(crate) Rc<dyn AsRef<[u8]>>);
impl Bytes {
    pub fn from_owned<T: AsRef<[u8]> + 'static>(v: T) -> Self {
        Bytes(Rc::new(v))
    }
}

// ---------------------------------------------------------------- tarih

#[derive(Clone, Copy)]
enum Zone {
    Local,
    Offset(i32),
}
#[derive(Clone, Copy)]
pub struct TimeZone(Zone);
impl TimeZone {
    pub fn local() -> Self {
        TimeZone(Zone::Local)
    }
    pub fn from_offset(secs: i32) -> Self {
        TimeZone(Zone::Offset(secs))
    }
}
#[derive(Clone, Copy)]
pub struct DateTime {
    tm: libc::tm,
    ts: i64,
}
impl DateTime {
    pub fn from_unix_local(ts: i64) -> Result<Self, BoolError> {
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&ts, &mut tm).is_null() {
                return Err(BoolError("geçersiz tarih".into()));
            }
            Ok(DateTime { tm, ts })
        }
    }
    pub fn now_local() -> Result<Self, BoolError> {
        Self::from_unix_local(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64))
    }
    pub fn new(tz: &TimeZone, y: i32, mo: i32, d: i32, h: i32, mi: i32, s: f64) -> Result<Self, BoolError> {
        let dim = match mo {
            2 => 28 + i32::from((y % 4 == 0 && y % 100 != 0) || y % 400 == 0),
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => 0,
        };
        if !(1..=9999).contains(&y) || !(1..=dim).contains(&d) || !(0..24).contains(&h) || !(0..60).contains(&mi) || !(0.0..60.0).contains(&s) {
            return Err(BoolError("geçersiz tarih".into()));
        }
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            tm.tm_year = y - 1900;
            tm.tm_mon = mo - 1;
            tm.tm_mday = d;
            tm.tm_hour = h;
            tm.tm_min = mi;
            tm.tm_sec = s as i32;
            tm.tm_isdst = -1;
            let ts = match tz.0 {
                Zone::Local => libc::mktime(&mut tm),
                Zone::Offset(o) => {
                    let t = libc::timegm(&mut tm) - o as i64;
                    tm.tm_gmtoff = o as _;
                    t
                }
            };
            Ok(DateTime { tm, ts })
        }
    }
    pub fn to_local(&self) -> Result<Self, BoolError> {
        Self::from_unix_local(self.ts)
    }
    pub fn year(&self) -> i32 {
        self.tm.tm_year + 1900
    }
    pub fn month(&self) -> i32 {
        self.tm.tm_mon + 1
    }
    pub fn day_of_month(&self) -> i32 {
        self.tm.tm_mday
    }
    pub fn day_of_year(&self) -> i32 {
        self.tm.tm_yday + 1
    }
    /// ISO 8601 hafta numarası.
    pub fn week_of_year(&self) -> i32 {
        self.format("%V").ok().and_then(|s| s.parse().ok()).unwrap_or(0)
    }
    pub fn format(&self, f: &str) -> Result<GString, BoolError> {
        let c = std::ffi::CString::new(f).map_err(|e| BoolError(e.to_string()))?;
        let mut b = vec![0u8; 256];
        let n = unsafe { libc::strftime(b.as_mut_ptr() as *mut libc::c_char, b.len(), c.as_ptr(), &self.tm) };
        b.truncate(n);
        String::from_utf8(b).map_err(|e| BoolError(e.to_string()))
    }
}

// ---------------------------------------------------------------- yardımcılar

pub fn monotonic_time() -> i64 {
    unsafe {
        let mut t: libc::timespec = std::mem::zeroed();
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t);
        t.tv_sec * 1_000_000 + t.tv_nsec / 1000
    }
}
pub fn markup_escape_text(s: &str) -> GString {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '\'' => o.push_str("&#39;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
    o
}
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}
fn xdg(var: &str, def: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(v) if Path::new(&v).is_absolute() => PathBuf::from(v),
        _ => home_dir().join(def),
    }
}
pub fn user_config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}
pub fn user_data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}
pub fn user_cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache")
}
pub fn tmp_dir() -> PathBuf {
    std::env::temp_dir()
}
pub enum UserDirectory {
    Documents,
}
pub fn user_special_dir(_d: UserDirectory) -> Option<PathBuf> {
    let t = std::fs::read_to_string(user_config_dir().join("user-dirs.dirs")).ok()?;
    let l = t.lines().filter_map(|l| l.trim().strip_prefix("XDG_DOCUMENTS_DIR=")).next_back()?;
    let v = l.trim().trim_matches('"');
    Some(match v.strip_prefix("$HOME") {
        Some(r) => home_dir().join(r.trim_start_matches('/')),
        None => PathBuf::from(v),
    })
}
pub enum ChecksumType {
    Sha1,
}
pub fn compute_checksum_for_string(_t: ChecksumType, s: &str) -> Option<GString> {
    use sha1::Digest;
    Some(sha1::Sha1::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect())
}
pub fn uuid_string_random() -> GString {
    use std::io::Read;
    let mut b = [0u8; 16];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}
pub struct Uri;
impl Uri {
    pub fn unescape_string(s: &str, _illegal: Option<&str>) -> Option<GString> {
        let b = s.as_bytes();
        let mut o = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                let h = s.get(i + 1..i + 3)?;
                o.push(u8::from_str_radix(h, 16).ok()?);
                i += 3;
            } else {
                o.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8(o).ok()
    }
}
/// Dosya yolunu `file://` adresine çevirir.
pub fn path_to_uri(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut o = String::from("file://");
    for b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~!$&'()*+,;=:@".contains(b) {
            o.push(*b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

thread_local! {
    static PRGNAME: RefCell<String> = const { RefCell::new(String::new()) };
}
pub fn set_prgname(n: Option<&str>) {
    PRGNAME.with(|p| *p.borrow_mut() = n.unwrap_or("").to_string());
}
pub fn prgname() -> String {
    PRGNAME.with(|p| p.borrow().clone())
}
pub fn set_application_name(_n: &str) {}
