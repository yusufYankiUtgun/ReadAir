//! gdk karşılığı: tuşlar, değiştiriciler, sürükle-bırak türleri.

pub use crate::gfx::{Rectangle, Texture, RGBA};
use crate::glib::{Type, Value};
use std::path::PathBuf;

pub const BUTTON_PRIMARY: u32 = 1;
pub const BUTTON_MIDDLE: u32 = 2;
pub const BUTTON_SECONDARY: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ModifierType(pub u32);
impl ModifierType {
    pub const SHIFT_MASK: Self = Self(1);
    pub const LOCK_MASK: Self = Self(2);
    pub const CONTROL_MASK: Self = Self(4);
    pub const ALT_MASK: Self = Self(8);
    pub const BUTTON1_MASK: Self = Self(1 << 8);
    pub const BUTTON2_MASK: Self = Self(1 << 9);
    pub const BUTTON3_MASK: Self = Self(1 << 10);
    pub const SUPER_MASK: Self = Self(1 << 26);
    pub fn contains(self, o: Self) -> bool {
        self.0 & o.0 == o.0
    }
    pub fn intersects(self, o: Self) -> bool {
        self.0 & o.0 != 0
    }
    pub fn empty() -> Self {
        Self(0)
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}
impl std::ops::BitAnd for ModifierType {
    type Output = Self;
    fn bitand(self, o: Self) -> Self {
        Self(self.0 & o.0)
    }
}
impl std::ops::Sub for ModifierType {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self(self.0 & !o.0)
    }
}
impl std::ops::BitOr for ModifierType {
    type Output = Self;
    fn bitor(self, o: Self) -> Self {
        Self(self.0 | o.0)
    }
}

/// X11 keysym değeri.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Key(pub u32);
#[allow(non_upper_case_globals)]
impl Key {
    pub const a: Key = Key(0x61);
    pub const A: Key = Key(0x41);
    pub const c: Key = Key(0x63);
    pub const C: Key = Key(0x43);
    pub const j: Key = Key(0x6a);
    pub const k: Key = Key(0x6b);
    pub const n: Key = Key(0x6e);
    pub const p: Key = Key(0x70);
    pub const space: Key = Key(0x20);
    pub const BackSpace: Key = Key(0xff08);
    pub const Tab: Key = Key(0xff09);
    pub const Return: Key = Key(0xff0d);
    pub const Escape: Key = Key(0xff1b);
    pub const Home: Key = Key(0xff50);
    pub const Left: Key = Key(0xff51);
    pub const Up: Key = Key(0xff52);
    pub const Right: Key = Key(0xff53);
    pub const Down: Key = Key(0xff54);
    pub const Page_Up: Key = Key(0xff55);
    pub const Page_Down: Key = Key(0xff56);
    pub const End: Key = Key(0xff57);
    pub const Insert: Key = Key(0xff63);
    pub const Menu: Key = Key(0xff67);
    pub const KP_Enter: Key = Key(0xff8d);
    pub const KP_Home: Key = Key(0xff95);
    pub const KP_Left: Key = Key(0xff96);
    pub const KP_Up: Key = Key(0xff97);
    pub const KP_Right: Key = Key(0xff98);
    pub const KP_Down: Key = Key(0xff99);
    pub const KP_Page_Up: Key = Key(0xff9a);
    pub const KP_Page_Down: Key = Key(0xff9b);
    pub const KP_End: Key = Key(0xff9c);
    pub const KP_Insert: Key = Key(0xff9e);
    pub const KP_Delete: Key = Key(0xff9f);
    pub const KP_Add: Key = Key(0xffab);
    pub const KP_Subtract: Key = Key(0xffad);
    pub const Delete: Key = Key(0xffff);
    pub const F10: Key = Key(0xffc7);

    pub fn to_unicode(self) -> Option<char> {
        crate::keys::unicode(self.0)
    }
    /// Büyük/küçük harf farkını kaldırır.
    pub fn to_lower(self) -> Key {
        match self.0 {
            0x41..=0x5a | 0xc0..=0xd6 | 0xd8..=0xde => Key(self.0 + 0x20),
            _ => self,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DragAction(pub u32);
impl DragAction {
    pub const COPY: Self = Self(1);
    pub const MOVE: Self = Self(2);
    pub fn empty() -> Self {
        Self(0)
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}
impl std::ops::BitOr for DragAction {
    type Output = Self;
    fn bitor(self, o: Self) -> Self {
        Self(self.0 | o.0)
    }
}

#[derive(Clone)]
pub struct ContentProvider(pub(crate) Value);
impl ContentProvider {
    pub fn for_value(v: &Value) -> Self {
        ContentProvider(v.clone())
    }
}

/// Dosya yöneticisinden bırakılan dosyalar.
#[derive(Clone, Debug)]
pub struct FileList(pub Vec<PathBuf>);
impl FileList {
    pub fn static_type() -> Type {
        Type::FILES
    }
    pub fn files(&self) -> Vec<crate::gio::File> {
        self.0.iter().map(crate::gio::File::for_path).collect()
    }
}
impl crate::glib::FromValue for FileList {
    fn from_value(v: &Value) -> Option<Self> {
        if let Value::Files(f) = v { Some(FileList(f.clone())) } else { None }
    }
}

pub struct Display;
impl Display {
    pub fn default() -> Option<Display> {
        Some(Display)
    }
}
/// Sistem panosu (CLIPBOARD).
pub struct Clipboard;
impl Clipboard {
    pub fn set_text(&self, t: &str) {
        crate::x11::set_clipboard(t);
    }
}
impl crate::Widget {
    pub fn clipboard(&self) -> Clipboard {
        Clipboard
    }
}
