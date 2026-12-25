//! E-imza rozeti (başlık çubuğu) ve tıklayınca açılan ayrıntılar.

use gtk::prelude::*;

use crate::esign::{ESign, Integrity, Signature};

const NOTE: &str = "Sertifikanın güvenilir bir kuruluşça verildiği (nitelikli e-imza olup olmadığı) burada denetlenmez.";

pub struct Badge {
    pub button: gtk::MenuButton,
    icon: gtk::Image,
    label: gtk::Label,
    popover: gtk::Popover,
}

impl Badge {
    pub fn new() -> Badge {
        let icon = gtk::Image::from_icon_name("application-certificate-symbolic");
        icon.add_css_class("esign-icon");
        let label = gtk::Label::new(Some("E-imzalı"));
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&icon);
        content.append(&label);
        let popover = gtk::Popover::new();
        popover.add_css_class("esign-popover");
        let button = gtk::MenuButton::builder()
            .child(&content)
            .popover(&popover)
            .tooltip_text("E-imza ayrıntıları")
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        button.add_css_class("flat");
        button.add_css_class("esign-badge");
        Badge { button, icon, label, popover }
    }

    /// Belgenin e-imza durumunu gösterir; imzalı değilse rozet gizlenir.
    pub fn update(&self, esign: Option<&ESign>) {
        let Some(e) = esign.filter(|e| !e.signatures.is_empty()) else {
            self.popover.popdown();
            self.button.set_visible(false);
            return;
        };
        let overall = e.overall();
        let broken = overall == Integrity::Broken;
        self.icon.set_icon_name(Some(if broken { "dialog-warning-symbolic" } else { "application-certificate-symbolic" }));
        self.label.set_label(if broken { "İmza bozuk" } else { "E-imzalı" });
        set_state_class(self.button.upcast_ref(), overall);
        self.popover.set_child(Some(&details(e)));
        self.button.set_visible(true);
    }

    pub fn label_for_tests(&self) -> Option<String> {
        self.button.is_visible().then(|| self.label.label().to_string())
    }

    pub fn popover_for_tests(&self) -> gtk::Popover {
        self.popover.clone()
    }
}

fn set_state_class(w: &gtk::Widget, state: Integrity) {
    w.remove_css_class("valid");
    w.remove_css_class("broken");
    match state {
        Integrity::Valid { .. } => w.add_css_class("valid"),
        Integrity::Broken => w.add_css_class("broken"),
        _ => {}
    }
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).build();
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn details(e: &ESign) -> gtk::Widget {
    let overall = e.overall();
    let broken = overall == Integrity::Broken;
    let bx = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).width_request(320).build();

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let icon = gtk::Image::from_icon_name(if broken { "dialog-warning-symbolic" } else { "application-certificate-symbolic" });
    icon.set_pixel_size(32);
    icon.add_css_class("esign-head-icon");
    set_state_class(icon.upcast_ref(), overall);
    let titles = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).valign(gtk::Align::Center).build();
    titles.append(&label(if broken { "E-imza bozuk" } else { "E-imzalı belge" }, &["heading"]));
    titles.append(&label(&e.summary(), &["dim-label"]));
    head.append(&icon);
    head.append(&titles);
    bx.append(&head);

    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    list.add_css_class("boxed-list");
    for s in &e.signatures {
        list.append(&gtk::ListBoxRow::builder().activatable(false).child(&row(s)).build());
    }
    bx.append(&list);
    bx.append(&label(NOTE, &["caption", "dim-label"]));
    bx.upcast()
}

fn row(s: &Signature) -> gtk::Widget {
    let bx = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(3)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    bx.append(&label(&s.who(), &["esign-signer"]));
    if s.timestamp {
        bx.append(&label("Belge zaman damgası", &["dim-label"]));
    }
    if let Some(t) = &s.time {
        bx.append(&label(&t.text(), &["dim-label"]));
    }
    for (title, value) in [("Sertifikayı veren", &s.issuer), ("Neden", &s.reason), ("Yer", &s.location)] {
        if let Some(v) = value {
            bx.append(&label(&format!("{title}: {v}"), &["dim-label"]));
        }
    }
    let status = gtk::Box::builder().spacing(6).margin_top(4).build();
    match s.integrity {
        Integrity::Checking => {
            let spinner = gtk::Spinner::builder().spinning(true).width_request(16).height_request(16).build();
            status.append(&spinner);
        }
        Integrity::Valid { .. } => status.append(&gtk::Image::from_icon_name("emblem-ok-symbolic")),
        Integrity::Broken => status.append(&gtk::Image::from_icon_name("dialog-warning-symbolic")),
        Integrity::Unknown => {}
    }
    status.append(&label(s.integrity.text(), &[]));
    status.add_css_class(match s.integrity {
        Integrity::Valid { .. } => "success",
        Integrity::Broken => "error",
        _ => "dim-label",
    });
    bx.append(&status);
    bx.upcast()
}
