//! DOCX XML parçaları için küçük, salt okunur bir ağaç.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

#[derive(Debug, Default)]
pub struct Element {
    /// Önekli ad, ör. `w:p`.
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Debug)]
pub enum Node {
    Elem(Element),
    Text(String),
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// `w:val` gibi önekli ya da öneksiz özniteliği arar.
    pub fn val(&self) -> Option<&str> {
        self.attr("w:val").or_else(|| self.attr("val"))
    }

    pub fn elems(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Elem(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elems().find(|e| e.name == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.elems().filter(move |e| e.name == name)
    }

    /// Alt ağaçta ada göre ilk öğeyi bulur (derinlik öncelikli).
    pub fn find(&self, name: &str) -> Option<&Element> {
        for e in self.elems() {
            if e.name == name {
                return Some(e);
            }
            if let Some(found) = e.find(name) {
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

    /// Açma/kapama değeri: `<w:b/>` doğru, `<w:b w:val="0"/>` ya da "false" yanlış.
    pub fn on(&self) -> bool {
        !matches!(self.val(), Some("0") | Some("false") | Some("off") | Some("none"))
    }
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

/// XML metnini ağaca çevirir. Kök öğeyi döndürür.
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
                // Yalnızca metin taşıyan öğelerdeki metin anlamlıdır; boşluklar korunur.
                let parent = stack.last().unwrap();
                if matches!(parent.name.as_str(), "w:t" | "w:instrText" | "w:delText" | "a:t" | "wp:posOffset" | "wp:align") {
                    let text = t.xml10_content().into_owned();
                    stack.last_mut().unwrap().children.push(Node::Text(text));
                }
            }
            Ok(Event::GeneralRef(r)) => {
                let parent = stack.last().unwrap();
                if matches!(parent.name.as_str(), "w:t" | "w:instrText" | "a:t" | "wp:posOffset" | "wp:align") {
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
                stack.last_mut().unwrap().children.push(Node::Text(t.into_inner().into_owned()));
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
