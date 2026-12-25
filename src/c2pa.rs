//! PDF'e gömülü C2PA "Content Credentials" kaydı: belgeyi hangi araç üretti, yapay zekâ ile mi
//! oluşturuldu, kaydı kim imzaladı. Yalnız okunur; imza ve özetler doğrulanmaz.
//!
//! Kayıt, katalogdaki /AF dizisinde /AFRelationship /C2PA_Manifest olan dosyanın içindedir:
//! JUMBF kutuları (manifest deposu → manifestler → claim, assertions, signature) ve CBOR.

use mupdf::pdf::PdfDocument;
use mupdf::Document;

use crate::esign::SigTime;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Credentials {
    /// Kaydı oluşturan uygulama (ör. "ChatGPT").
    pub generator: Option<String>,
    /// Oluşturma eyleminin kaynağı, Türkçe (ör. "Yapay zekâ ile oluşturulmuş").
    pub source: Option<String>,
    /// Eylemi yapan yazılım/model (ör. "gpt-6-luna").
    pub agent: Option<String>,
    /// İmzalayan sertifikanın kurumu (doğrulanmadı).
    pub signer: Option<String>,
    pub when: Option<SigTime>,
}

pub fn scan(doc: &Document) -> Option<Credentials> {
    let pdf = PdfDocument::try_from(doc.clone()).ok()?;
    let af = pdf.catalog().ok()?.get_dict("AF").ok()??;
    let n = af.len().ok()?.min(32);
    for i in 0..n {
        let Ok(Some(spec)) = af.get_array(i as i32) else { continue };
        let rel = spec.get_dict("AFRelationship").ok().flatten().and_then(|r| r.as_name().ok());
        if rel.as_deref() != Some(b"C2PA_Manifest".as_slice()) {
            continue;
        }
        let Some(stream) = spec.get_dict("EF").ok().flatten().and_then(|ef| ef.get_dict("F").ok().flatten()) else { continue };
        if let Some(c) = stream.read_stream().ok().and_then(|data| parse(&data)) {
            return Some(c);
        }
    }
    None
}

/// Manifest deposundaki son (etkin) manifesti okur.
pub fn parse(data: &[u8]) -> Option<Credentials> {
    let store = boxes(data).into_iter().find(|b| b.label() == Some("c2pa"))?;
    let manifest = store.children().into_iter().filter(|b| b.kind() == Some(*b"c2ma")).last()?;
    let parts = manifest.children();
    let find = |pred: &dyn Fn(&str) -> bool| parts.iter().find(|b| b.label().is_some_and(pred)).and_then(|b| b.cbor());
    let mut c = Credentials::default();

    if let Some(claim) = find(&|l| l.starts_with("c2pa.claim")) {
        let info = claim.get("claim_generator_info").map(|i| match i {
            Cbor::Array(a) => a.first().cloned().unwrap_or(Cbor::Null),
            other => other.clone(),
        });
        c.generator = info
            .as_ref()
            .and_then(|i| i.get("name"))
            .and_then(Cbor::text)
            .or_else(|| claim.get("claim_generator").and_then(Cbor::text).map(|g| g.split_whitespace().next().unwrap_or(g)))
            .map(str::to_string);
    }

    let assertions = parts.iter().find(|b| b.label() == Some("c2pa.assertions")).map(|b| b.children()).unwrap_or_default();
    let actions = assertions.iter().find(|b| b.label().is_some_and(|l| l.starts_with("c2pa.actions"))).and_then(|b| b.cbor());
    if let Some(Cbor::Array(list)) = actions.as_ref().and_then(|a| a.get("actions")) {
        let created = list.iter().find(|a| a.get("action").and_then(Cbor::text) == Some("c2pa.created")).or(list.first());
        if let Some(a) = created {
            c.source = a.get("digitalSourceType").and_then(Cbor::text).and_then(source_text).map(str::to_string);
            c.agent = a
                .get("softwareAgent")
                .and_then(|s| s.text().or_else(|| s.get("name").and_then(Cbor::text)))
                .map(str::to_string)
                .filter(|s| Some(s) != c.generator.as_ref());
            c.when = a.get("when").and_then(Cbor::text).and_then(iso_time);
        }
    }

    if let Some(sig) = find(&|l| l == "c2pa.signature") {
        c.signer = signer(&sig);
    }
    (c != Credentials::default()).then_some(c)
}

fn source_text(uri: &str) -> Option<&'static str> {
    Some(match uri.rsplit('/').next()? {
        "trainedAlgorithmicMedia" => "Yapay zekâ ile oluşturulmuş",
        "compositeWithTrainedAlgorithmicMedia" => "Yapay zekâ ile düzenlenmiş",
        "algorithmicMedia" => "Algoritmayla üretilmiş",
        "digitalCapture" => "Cihazla çekilmiş",
        "digitalCreation" => "Dijital olarak oluşturulmuş",
        "composite" | "compositeCapture" => "Birleştirilmiş",
        _ => return None,
    })
}

/// "2026-11-03T08:14:12.57Z" → UTC zaman.
fn iso_time(s: &str) -> Option<SigTime> {
    let num = |r: std::ops::Range<usize>| s.get(r).and_then(|v| v.parse::<u32>().ok());
    let t = SigTime {
        year: num(0..4)? as i32,
        month: num(5..7)?,
        day: num(8..10)?,
        hour: num(11..13)?,
        minute: num(14..16)?,
        second: num(17..19).unwrap_or(0),
        offset: Some(0),
    };
    ((1..=12).contains(&t.month) && (1..=31).contains(&t.day)).then_some(t)
}

/// COSE_Sign1'in x5chain başlığındaki ilk (imzalayan) sertifikanın kurumu.
fn signer(sig: &Cbor) -> Option<String> {
    let sig = match sig {
        Cbor::Tag(inner) => inner.as_ref(),
        other => other,
    };
    let Cbor::Array(parts) = sig else { return None };
    let protected = parts.first().and_then(|p| match p {
        Cbor::Bytes(b) => decode(b),
        _ => None,
    });
    let chain = [protected.as_ref(), parts.get(1)].into_iter().flatten().find_map(|h| h.get_int(33).cloned())?;
    let leaf = match &chain {
        Cbor::Array(a) => a.first()?.clone(),
        other => other.clone(),
    };
    match leaf {
        Cbor::Bytes(der) => crate::esign::cert_org(&der),
        _ => None,
    }
}

// --- JUMBF ---

struct Jumbf<'a> {
    kind: [u8; 4],
    body: &'a [u8],
}

fn boxes(mut d: &[u8]) -> Vec<Jumbf<'_>> {
    let mut out = Vec::new();
    while d.len() >= 8 && out.len() < 256 {
        let len = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) as usize;
        let kind = [d[4], d[5], d[6], d[7]];
        let (head, len) = match len {
            0 => (8, d.len()),
            1 if d.len() >= 16 => (16, u64::from_be_bytes(d[8..16].try_into().ok().unwrap_or_default()) as usize),
            n => (8, n),
        };
        if len < head || len > d.len() {
            break;
        }
        out.push(Jumbf { kind, body: &d[head..len] });
        d = &d[len..];
    }
    out
}

impl<'a> Jumbf<'a> {
    /// Süper kutunun (jumb) açıklama kutusu (jumd): 16 baytlık tür kimliği, bayraklar, etiket.
    fn desc(&self) -> Option<&'a [u8]> {
        if &self.kind != b"jumb" {
            return None;
        }
        boxes(self.body).first().filter(|b| &b.kind == b"jumd").map(|b| b.body)
    }

    /// Tür kimliğinin ilk dört baytı (ör. "c2ma" manifest, "cbor").
    fn kind(&self) -> Option<[u8; 4]> {
        self.desc().filter(|d| d.len() >= 17).map(|d| [d[0], d[1], d[2], d[3]])
    }

    fn label(&self) -> Option<&'a str> {
        let d = self.desc().filter(|d| d.len() > 17 && d[16] & 0x02 != 0)?;
        let rest = &d[17..];
        std::str::from_utf8(&rest[..rest.iter().position(|&c| c == 0)?]).ok()
    }

    fn children(&self) -> Vec<Jumbf<'a>> {
        if &self.kind != b"jumb" {
            return Vec::new();
        }
        boxes(self.body).into_iter().skip(1).collect()
    }

    fn cbor(&self) -> Option<Cbor> {
        self.children().into_iter().find(|b| &b.kind == b"cbor").and_then(|b| decode(b.body))
    }
}

// --- CBOR (yalnız gereken kadarı) ---

#[derive(Clone, Debug)]
enum Cbor {
    Int(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    Tag(Box<Cbor>),
    Null,
}

impl Cbor {
    fn text(&self) -> Option<&str> {
        match self {
            Cbor::Text(s) => Some(s),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Cbor> {
        match self {
            Cbor::Map(m) => m.iter().find(|(k, _)| k.text() == Some(key)).map(|(_, v)| v),
            _ => None,
        }
    }

    fn get_int(&self, key: i128) -> Option<&Cbor> {
        match self {
            Cbor::Map(m) => m.iter().find(|(k, _)| matches!(k, Cbor::Int(n) if *n == key)).map(|(_, v)| v),
            _ => None,
        }
    }
}

fn decode(d: &[u8]) -> Option<Cbor> {
    item(d, &mut 0, 0)
}

fn item(d: &[u8], i: &mut usize, depth: usize) -> Option<Cbor> {
    if depth > 32 {
        return None;
    }
    let ib = *d.get(*i)?;
    *i += 1;
    let (major, ai) = (ib >> 5, ib & 0x1f);
    let mut uint = |n: usize| -> Option<u64> {
        let b = d.get(*i..*i + n)?;
        *i += n;
        Some(b.iter().fold(0u64, |a, &x| (a << 8) | x as u64))
    };
    let v = match ai {
        0..=23 => ai as u64,
        24 => uint(1)?,
        25 => uint(2)?,
        26 => uint(4)?,
        27 => uint(8)?,
        // Belirsiz uzunluk C2PA'da kullanılmaz.
        _ => return None,
    };
    let len = |v: u64| usize::try_from(v).ok().filter(|&n| n <= d.len());
    Some(match major {
        0 => Cbor::Int(v as i128),
        1 => Cbor::Int(-1 - v as i128),
        2 | 3 => {
            let n = len(v)?;
            let b = d.get(*i..*i + n)?;
            *i += n;
            if major == 2 { Cbor::Bytes(b.to_vec()) } else { Cbor::Text(String::from_utf8_lossy(b).into_owned()) }
        }
        4 => Cbor::Array((0..len(v)?).map(|_| item(d, i, depth + 1)).collect::<Option<_>>()?),
        5 => Cbor::Map((0..len(v)?).map(|_| Some((item(d, i, depth + 1)?, item(d, i, depth + 1)?))).collect::<Option<_>>()?),
        6 => Cbor::Tag(Box::new(item(d, i, depth + 1)?)),
        // Basit değerler ve kayan noktalı sayılar (bayt sayısı yukarıda tüketildi).
        _ => Cbor::Null,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jumb(desc_type: &[u8; 4], label: &str, content: &[u8]) -> Vec<u8> {
        let mut d = desc_type.to_vec();
        d.extend([0; 12]);
        d.push(0x03);
        d.extend(label.as_bytes());
        d.push(0);
        let mut jumd = ((d.len() + 8) as u32).to_be_bytes().to_vec();
        jumd.extend(b"jumd");
        jumd.extend(d);
        let mut out = ((jumd.len() + content.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend(b"jumb");
        out.extend(jumd);
        out.extend(content);
        out
    }

    fn cbor_box(c: &[u8]) -> Vec<u8> {
        let mut out = ((c.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend(b"cbor");
        out.extend(c);
        out
    }

    fn text(s: &str) -> Vec<u8> {
        let mut out = vec![0x60 | s.len() as u8];
        out.extend(s.as_bytes());
        out
    }

    #[test]
    fn reads_generator_source_agent_and_time() {
        // {"claim_generator_info": {"name": "ChatGPT"}}
        let mut claim = vec![0xA1];
        claim.extend(text("claim_generator_info"));
        claim.push(0xA1);
        claim.extend(text("name"));
        claim.extend(text("ChatGPT"));
        // {"actions": [{"action": "c2pa.created", "digitalSourceType": ".../trainedAlgorithmicMedia",
        //   "softwareAgent": {"name": "gpt-x"}, "when": "2026-11-03T08:14:12Z"}]}
        let mut act = vec![0xA1];
        act.extend(text("actions"));
        act.extend([0x81, 0xA4]);
        act.extend(text("action"));
        act.extend(text("c2pa.created"));
        act.extend(text("digitalSourceType"));
        let dst = "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia";
        act.extend([0x78, dst.len() as u8]);
        act.extend(dst.as_bytes());
        act.extend(text("softwareAgent"));
        act.push(0xA1);
        act.extend(text("name"));
        act.extend(text("gpt-x"));
        act.extend(text("when"));
        act.extend(text("2026-11-03T08:14:12Z"));

        let assertions = jumb(b"c2as", "c2pa.assertions", &jumb(b"cbor", "c2pa.actions.v2", &cbor_box(&act)));
        let mut manifest_body = assertions;
        manifest_body.extend(jumb(b"c2cl", "c2pa.claim.v2", &cbor_box(&claim)));
        let store = jumb(b"c2pa", "c2pa", &jumb(b"c2ma", "urn:c2pa:x", &manifest_body));

        let c = parse(&store).expect("okunmalı");
        assert_eq!(c.generator.as_deref(), Some("ChatGPT"));
        assert_eq!(c.source.as_deref(), Some("Yapay zekâ ile oluşturulmuş"));
        assert_eq!(c.agent.as_deref(), Some("gpt-x"));
        assert_eq!(c.when.map(|t| (t.year, t.month, t.day, t.hour)), Some((2026, 11, 3, 8)));
        assert_eq!(c.signer, None);
    }

    #[test]
    fn garbage_is_none() {
        assert_eq!(parse(b"not a jumbf"), None);
        assert_eq!(parse(&[0, 0, 0, 8, b'j', b'u', b'm', b'b']), None);
    }
}
