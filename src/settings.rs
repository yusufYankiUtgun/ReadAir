//! Kalıcı ayarlar: ~/.config/readair/settings.json (Python sürümüyle aynı biçim).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::glib;
use serde_json::{json, Map, Value};

use crate::themes;

const MAX_RECENT: usize = 12;
const MAX_FILES: usize = 300;

pub fn config_dir() -> PathBuf {
    glib::user_config_dir().join("readair")
}

fn defaults() -> Map<String, Value> {
    let v = json!({
        "page_theme": themes::DEFAULT_THEME,
        "custom_bg": themes::DEFAULT_CUSTOM_BG,
        "custom_fg": themes::DEFAULT_CUSTOM_FG,
        "vibrance": themes::DEFAULT_VIBRANCE,
        "page_brightness": themes::DEFAULT_BRIGHTNESS,
        "preserve_images": true,
        "ui_style": "system",
        "docx_engine": "native",
        "sidebar": true,
        "library_sort": "recent",
        "library_sidebar": true,
        "library_folders_open": true,
        "library_sidebar_width": 0.0,
        "library_folder_align": "center",
        "library_doc_align": "center",
        "window": [1100, 820, false],
        "recent": [],
        "files": {},
    });
    v.as_object().cloned().unwrap_or_default()
}

type Listener = Box<dyn Fn(&str)>;

pub struct Inner {
    data: Map<String, Value>,
    save_source: Option<glib::SourceId>,
    listeners: Vec<Listener>,
}

/// Paylaşılan ayar nesnesi; değişikliklerde dinleyicilere anahtar adı bildirilir.
#[derive(Clone)]
pub struct Settings(Rc<RefCell<Inner>>);

impl Settings {
    pub fn load() -> Settings {
        let mut data = defaults();
        let path = config_dir().join("settings.json");
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(Value::Object(loaded)) = serde_json::from_str::<Value>(&text) {
                for (k, v) in loaded {
                    if data.contains_key(&k) {
                        data.insert(k, v);
                    }
                }
            }
        }
        Settings(Rc::new(RefCell::new(Inner { data, save_source: None, listeners: Vec::new() })))
    }

    pub fn get(&self, key: &str) -> Value {
        self.0.borrow().data.get(key).cloned().unwrap_or(Value::Null)
    }

    pub fn str(&self, key: &str) -> String {
        self.get(key).as_str().unwrap_or_default().to_string()
    }

    pub fn bool(&self, key: &str) -> bool {
        self.get(key).as_bool().unwrap_or(false)
    }

    pub fn f64(&self, key: &str) -> f64 {
        self.get(key).as_f64().unwrap_or(0.0)
    }

    pub fn set(&self, key: &str, value: impl Into<Value>) {
        let value = value.into();
        {
            let mut inner = self.0.borrow_mut();
            if inner.data.get(key) == Some(&value) {
                return;
            }
            inner.data.insert(key.to_string(), value);
        }
        self.save_later();
        self.notify(key);
    }

    pub fn connect_changed(&self, f: impl Fn(&str) + 'static) {
        self.0.borrow_mut().listeners.push(Box::new(f));
    }

    fn notify(&self, key: &str) {
        // Dinleyiciler ayarları okuyabilsin diye ödünç alma bırakılarak çağrılır.
        let listeners = std::mem::take(&mut self.0.borrow_mut().listeners);
        for l in &listeners {
            l(key);
        }
        let mut inner = self.0.borrow_mut();
        let added = std::mem::take(&mut inner.listeners);
        inner.listeners = listeners;
        inner.listeners.extend(added);
    }

    // --- son dosyalar ve dosya başına konum ---

    pub fn add_recent(&self, path: &str) {
        let mut recent: Vec<Value> = self
            .get("recent")
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.as_str() != Some(path))
            .collect();
        recent.insert(0, Value::from(path));
        recent.truncate(MAX_RECENT);
        self.set("recent", Value::Array(recent));
    }

    /// Belge taşınınca okuma konumu ve son dosyalar listesi yeni yola aktarılır.
    pub fn rename_file(&self, old: &str, new: &str) {
        {
            let mut inner = self.0.borrow_mut();
            if let Some(Value::Object(files)) = inner.data.get_mut("files") {
                if let Some(v) = files.shift_remove(old) {
                    files.insert(new.to_string(), v);
                }
            }
            if let Some(Value::Array(recent)) = inner.data.get_mut("recent") {
                for p in recent.iter_mut() {
                    if p.as_str() == Some(old) {
                        *p = Value::from(new);
                    }
                }
            }
        }
        self.save_later();
    }

    pub fn file_state(&self, path: &str) -> Option<Map<String, Value>> {
        self.get("files").get(path).and_then(|v| v.as_object().cloned())
    }

    pub fn set_file_state(&self, path: &str, state: Map<String, Value>) {
        {
            let mut inner = self.0.borrow_mut();
            let files = inner.data.entry("files").or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(files) = files {
                files.shift_remove(path);
                files.insert(path.to_string(), Value::Object(state));
                while files.len() > MAX_FILES {
                    let first = files.keys().next().cloned();
                    if let Some(k) = first {
                        files.shift_remove(&k);
                    }
                }
            }
        }
        self.save_later();
    }

    // --- kaydetme ---

    fn save_later(&self) {
        if self.0.borrow().save_source.is_some() {
            return;
        }
        let this = self.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || {
            this.0.borrow_mut().save_source = None;
            this.save_now();
        });
        self.0.borrow_mut().save_source = Some(id);
    }

    pub fn save_now(&self) {
        if let Some(id) = self.0.borrow_mut().save_source.take() {
            id.remove();
        }
        let dir = config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("settings.json");
        let tmp = dir.join("settings.json.tmp");
        let text = serde_json::to_string_pretty(&Value::Object(self.0.borrow().data.clone())).unwrap_or_default();
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}
