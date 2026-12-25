//! Klavye kısayolları penceresi (GtkShortcutsWindow görünümü): gruplar sütunlara dizilir, üstte arama.

use crate::adw::{Dialog, HeaderBar, StatusPage, ToolbarView};
use crate::widget::Orientation::{Horizontal, Vertical};
use crate::widget::{Align, Widget};
use crate::{keys, Label, PolicyType, ScrolledWindow, SearchBar, SearchEntry, Stack, ToggleButton};

/// `(grup başlığı, [(açıklama, "kısayol kısayol")])`
pub type Groups = &'static [(&'static str, &'static [(&'static str, &'static str)])];
/// Bir sütuna sığan en çok satır (grup başlıkları dahil).
const MAX_ROWS: usize = 15;
const GAP: i32 = 22;

fn keys_box(accels: &str) -> crate::Box {
    let b = crate::Box::tagged("shortcut", Horizontal);
    b.set_valign(Align::Center);
    b.set_spacing(6);
    let dim = |t: &str| {
        let l = Label::new(Some(t));
        l.add_css_class("dim-label");
        b.append(&l);
    };
    for (i, a) in accels.split(' ').enumerate() {
        if i > 0 {
            dim("/");
        }
        let mut parts = keys::accel_parts(a);
        let key = parts.pop().unwrap_or_default();
        parts.sort_by_key(|m| ["Shift", "Ctrl", "Alt", "Super"].iter().position(|x| x == m));
        let mods = parts.len();
        parts.push(if key == "Enter" { "⏎".into() } else { key });
        for (j, k) in parts.iter().enumerate() {
            if j > 0 {
                dim("+");
            }
            let l = Label::new(Some(k));
            l.add_css_class("keycap");
            if j < mods {
                l.set_size_request(50, -1);
            }
            b.append(&l);
        }
    }
    b
}
/// Satırlar; tuş kutuları aynı genişliktedir.
fn rows(items: &[(&str, &str)], into: &crate::Box) {
    let keys: Vec<crate::Box> = items.iter().map(|i| keys_box(i.1)).collect();
    let w = keys.iter().map(|k| k.measure(Horizontal, -1).1).max().unwrap_or(0);
    for (k, (title, _)) in keys.iter().zip(items) {
        let row = crate::Box::new(Horizontal, 12);
        let slot = crate::Box::new(Horizontal, 0);
        slot.set_size_request(w, -1);
        slot.append(k);
        row.append(&slot);
        let l = Label::new(Some(title));
        l.set_halign(Align::Start);
        row.append(&l);
        into.append(&row);
    }
}
fn columns(groups: Groups) -> crate::Box {
    let all = crate::Box::new(Horizontal, GAP);
    all.set_margins(20);
    let mut used = 0;
    // Aynı sütundaki tuş kutuları hizalı durur.
    let mut pending: Vec<usize> = Vec::new();
    let mut cols: Vec<Vec<usize>> = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        let n = g.1.len() + 1;
        if used > 0 && used + n > MAX_ROWS {
            cols.push(std::mem::take(&mut pending));
            used = 0;
        }
        used += n;
        pending.push(i);
    }
    cols.push(pending);
    for c in cols {
        let b = crate::Box::new(Vertical, GAP);
        let w = c.iter().flat_map(|i| groups[*i].1).map(|x| keys_box(x.1).measure(Horizontal, -1).1).max().unwrap_or(0);
        for i in c {
            let g = crate::Box::new(Vertical, 10);
            let t = Label::builder().label(groups[i].0).xalign(0.0).build();
            g.append(&t);
            rows(groups[i].1, &g);
            for r in g.kids().iter().skip(1) {
                if let Some(s) = r.first_child() {
                    s.set_size_request(w, -1);
                }
            }
            b.append(&g);
        }
        all.append(&b);
    }
    all
}

pub fn show(parent: &Widget, groups: Groups) {
    let toggle = ToggleButton::builder().icon_name("edit-find-symbolic").tooltip_text("Ara").build();
    let header = HeaderBar::new();
    header.pack_start(&toggle);
    let entry = SearchEntry::builder().placeholder_text("Kısayolları Ara").width_request(320).build();
    let bar = SearchBar::builder().child(&entry).build();
    bar.connect_entry(&entry);
    let stack = Stack::new();
    let scroll = |c: &Widget| ScrolledWindow::builder().child(c).propagate_natural_height(true).propagate_natural_width(true).hscrollbar_policy(PolicyType::Automatic).build();
    let main = columns(groups);
    let want = main.measure(Horizontal, -1).1;
    stack.add_named(&scroll(&main), Some("main"));
    let results = crate::Box::new(Vertical, 10);
    results.set_margins(20);
    stack.add_named(&scroll(&results), Some("results"));
    stack.add_named(&StatusPage::builder().icon_name("edit-find-symbolic").title("Sonuç Bulunamadı").description("Farklı bir arama deneyin").build(), Some("none"));
    let tv = ToolbarView::new();
    tv.add_top_bar(&header);
    tv.add_top_bar(&bar);
    tv.set_content(Some(&stack));
    let d = Dialog::builder().title("Kısayollar").content_width(want).child(&tv).build();
    let (b, t) = (bar.clone(), toggle.downgrade());
    toggle.connect_toggled(move |t| b.set_search_mode(t.is_active()));
    bar.connect_search_mode_enabled_notify({
        let b = bar.downgrade();
        move |_| {
            if let (Some(t), Some(b)) = (t.upgrade(), b.upgrade()) {
                t.set_active(b.is_search_mode());
            }
        }
    });
    let (st, res) = (stack.downgrade(), results.downgrade());
    entry.connect_search_changed(move |e| {
        let (Some(st), Some(res)) = (st.upgrade(), res.upgrade()) else { return };
        let q = e.text().to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        while let Some(c) = res.first_child() {
            c.unparent();
        }
        if words.is_empty() {
            return st.set_visible_child_name("main");
        }
        let hit: Vec<(&str, &str)> =
            groups.iter().flat_map(|g| g.1.iter().copied()).filter(|(t, _)| words.iter().all(|w| t.to_lowercase().contains(w))).collect();
        if hit.is_empty() {
            return st.set_visible_child_name("none");
        }
        rows(&hit, &res);
        st.set_visible_child_name("results");
    });
    d.present(Some(parent));
}
