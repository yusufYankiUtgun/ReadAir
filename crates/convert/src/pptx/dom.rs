//! PPTX (PresentationML / DrawingML) XML parçaları için küçük, salt okunur ağaç.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

pub const EMU_PER_PT: f32 = 12700.0;

#[derive(Clone, Debug, Default)]
pub struct Element {
    /// Önekli ad, ör. `p:sp`, `a:p`, `a:t`.
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug)]
pub enum Node {
    Elem(Element),
    Text(String),
}

impl Element {
    /// Ad alanı önekinden sonraki yerel ad (`p:xfrm` → `xfrm`).
    pub fn local_name(&self) -> &str {
        self.name.split_once(':').map(|(_, l)| l).unwrap_or(&self.name)
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// Tam ad ya da yerel ada göre öznitelik arar (`r:id` veya `id`).
    pub fn attr_local(&self, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == local || k.split_once(':').is_some_and(|(_, l)| l == local))
            .map(|(_, v)| v.as_str())
    }

    pub fn attr_i64(&self, name: &str) -> Option<i64> {
        self.attr(name)?.trim().parse::<i64>().ok()
    }

    pub fn attr_f32(&self, name: &str) -> Option<f32> {
        self.attr(name)?.trim().parse::<f32>().ok()
    }

    pub fn attr_bool(&self, name: &str) -> Option<bool> {
        match self.attr(name)? {
            "1" | "true" | "t" | "on" => Some(true),
            "0" | "false" | "f" | "off" => Some(false),
            _ => None,
        }
    }

    /// EMU cinsinden özniteliği puntoya çevirir (`1 pt = 12700 EMU`).
    pub fn emu(&self, name: &str) -> Option<f32> {
        self.attr_f32(name).map(|v| v / EMU_PER_PT)
    }

    pub fn elems(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Elem(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child_local(&self, local: &str) -> Option<&Element> {
        self.elems().find(|e| e.local_name() == local)
    }

    pub fn children_local<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.elems().filter(move |e| e.local_name() == local)
    }

    pub fn find_local(&self, local: &str) -> Option<&Element> {
        for e in self.elems() {
            if e.local_name() == local {
                return Some(e);
            }
            if let Some(found) = e.find_local(local) {
                return Some(found);
            }
        }
        None
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for n in &self.children {
            match n {
                Node::Text(t) => out.push_str(t),
                Node::Elem(e) => out.push_str(&e.text()),
            }
        }
        out
    }
}

fn keeps_text(tag: &str) -> bool {
    let local = tag.split_once(':').map(|(_, l)| l).unwrap_or(tag);
    matches!(
        local,
        "t" | "v" | "f" | "tableStyleId" | "title" | "creator" | "subject" | "keywords" | "description"
    )
}

fn start(e: &BytesStart) -> Element {
    let name = e.name().as_ref().to_string();
    let attrs = e
        .attributes()
        .flatten()
        .map(|a| {
            let key = a.key.as_ref().to_string();
            #[allow(deprecated)]
            let value = a.unescape_value().map(|v| v.into_owned()).unwrap_or_else(|_| a.value.to_string());
            (key, value)
        })
        .collect();
    Element { name, attrs, children: Vec::new() }
}

/// XML baytlarını salt okunur ağaca çevirir.
pub fn parse(xml: &[u8]) -> Result<Element, String> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Element> = vec![Element { name: "#root".into(), ..Default::default() }];
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => stack.push(start(&e)),
            Ok(Event::Empty(e)) => {
                let el = start(&e);
                stack.last_mut().unwrap().children.push(Node::Elem(el));
            }
            Ok(Event::End(_)) => {
                if stack.len() > 1 {
                    let el = stack.pop().unwrap();
                    stack.last_mut().unwrap().children.push(Node::Elem(el));
                }
            }
            Ok(Event::Text(t)) => {
                let parent = stack.last().unwrap();
                if keeps_text(&parent.name) {
                    let text = t.xml10_content().into_owned();
                    stack.last_mut().unwrap().children.push(Node::Text(text));
                }
            }
            Ok(Event::GeneralRef(r)) => {
                let parent = stack.last().unwrap();
                if keeps_text(&parent.name) {
                    let ch = match r.resolve_char_ref() {
                        Ok(Some(c)) => Some(c),
                        _ => match r.xml10_content().as_ref() {
                            "amp" => Some('&'),
                            "lt" => Some('<'),
                            "gt" => Some('>'),
                            "quot" => Some('"'),
                            "apos" => Some('\''),
                            _ => None,
                        },
                    };
                    if let Some(c) = ch {
                        stack.last_mut().unwrap().children.push(Node::Text(c.to_string()));
                    }
                }
            }
            Ok(Event::CData(t)) => {
                let parent = stack.last().unwrap();
                if keeps_text(&parent.name) {
                    stack.last_mut().unwrap().children.push(Node::Text(t.into_inner().into_owned()));
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("XML hatası: {e}")),
        }
        buf.clear();
    }
    while stack.len() > 1 {
        let el = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(Node::Elem(el));
    }
    let mut root = stack.pop().unwrap();
    match root.children.pop() {
        Some(Node::Elem(e)) => Ok(e),
        _ => Err("boş XML".into()),
    }
}

/// `mc:AlternateContent` düğümünü çözümler: matematik (`a14:m`) varsa `Choice`,
/// aksi halde standart OOXML uyumlu `Fallback` (yoksa `Choice`) seçilir.
pub fn unwrap_alternate(el: &Element) -> Option<&Element> {
    let choice = el.child_local("Choice");
    let fallback = el.child_local("Fallback");
    if let Some(c) = choice {
        if c.find_local("oMath").is_some() || c.find_local("oMathPara").is_some() {
            return Some(c);
        }
    }
    fallback.or(choice)
}
