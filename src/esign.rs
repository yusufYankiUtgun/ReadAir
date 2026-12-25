//! PDF e-imzaları.
//!
//! - [`scan`] (render iş parçacığı): AcroForm imza alanlarını bulur; imzalayanı, sertifikayı
//!   vereni ve imza zamanını imza sözlüğünden ve imzanın içindeki sertifikadan okur.
//! - [`verify`] (ayrı iş parçacığı): imzalanan bayt aralıklarının özetini alıp CMS imzasını
//!   sertifikanın açık anahtarıyla doğrular (pdfsig'deki "Signature Validation" gibi).
//!
//! Sertifika zinciri, iptal (CRL/OCSP) ve güvenilir kök denetimi yapılmaz: "değiştirilmemiş"
//! yalnızca imzanın matematiksel olarak doğru olduğunu ve imzalanan baytların değişmediğini söyler.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use gtk::glib;
use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::Document;
use rsa::traits::PublicKeyParts;
use rsa::{BigUint, Pkcs1v15Sign, Pss, RsaPublicKey};
use sha1::Sha1;
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};

/// İmzanın beyan ettiği zaman (PDF /M, CMS signingTime ya da zaman damgası).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SigTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// UTC farkı (dakika); yoksa yerel saat sayılır.
    pub offset: Option<i32>,
}

impl SigTime {
    fn checked(self) -> Option<SigTime> {
        let ok = (1..=12).contains(&self.month)
            && (1..=31).contains(&self.day)
            && self.hour <= 23
            && self.minute <= 59
            && self.second <= 60;
        ok.then_some(self)
    }

    /// Yerel saatle "gg.aa.yyyy SS:dd".
    pub fn text(&self) -> String {
        let tz = match self.offset {
            Some(m) => glib::TimeZone::from_offset(m * 60),
            None => glib::TimeZone::local(),
        };
        glib::DateTime::new(
            &tz,
            self.year,
            self.month as i32,
            self.day as i32,
            self.hour as i32,
            self.minute as i32,
            self.second.min(59) as f64,
        )
        .and_then(|d| d.to_local())
        .and_then(|d| d.format("%d.%m.%Y %H:%M"))
        .map(|s| s.to_string())
        .unwrap_or_else(|_| format!("{:02}.{:02}.{} {:02}:{:02}", self.day, self.month, self.year, self.hour, self.minute))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Integrity {
    /// Denetim sürüyor.
    Checking,
    /// İmza doğru ve imzalanan baytlar değişmemiş. `whole`: imza dosyanın tamamını kapsıyor
    /// (değilse imzadan sonra belgeye ekleme yapılmış, ör. ikinci bir imza).
    Valid { whole: bool },
    /// Belge imzalandıktan sonra değiştirilmiş ya da imza bozuk.
    Broken,
    /// Desteklenmeyen imza türü ya da algoritması: karar verilemedi.
    Unknown,
}

impl Integrity {
    pub fn text(self) -> &'static str {
        match self {
            Integrity::Checking => "Denetleniyor…",
            Integrity::Valid { whole: true } => "İmzadan sonra değiştirilmemiş",
            Integrity::Valid { whole: false } => "İmzalanan hâli değişmemiş; sonradan ekleme yapılmış",
            Integrity::Broken => "İmzadan sonra değiştirilmiş: imza geçersiz",
            Integrity::Unknown => "Denetlenemedi (desteklenmeyen imza türü)",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Signature {
    pub signer: Option<String>,
    pub issuer: Option<String>,
    pub time: Option<SigTime>,
    pub reason: Option<String>,
    pub location: Option<String>,
    /// Belge zaman damgası (ETSI.RFC3161): bir kişi değil, zaman damgası sunucusu imzalar.
    pub timestamp: bool,
    pub integrity: Integrity,
}

impl Signature {
    pub fn who(&self) -> String {
        self.signer.clone().unwrap_or_else(|| (if self.timestamp { "Zaman damgası" } else { "Bilinmeyen imzacı" }).to_string())
    }
}

/// Bir PDF'in e-imza durumu.
#[derive(Clone, Debug, Default)]
pub struct ESign {
    pub signatures: Vec<Signature>,
    /// İmzalanmamış (boş) imza alanı sayısı.
    pub empty_fields: usize,
}

impl ESign {
    /// Tüm imzaların ortak durumu: biri bozuksa bozuk, hepsi doğruysa doğru.
    pub fn overall(&self) -> Integrity {
        let all = |f: fn(Integrity) -> bool| self.signatures.iter().all(|s| f(s.integrity));
        if self.signatures.iter().any(|s| s.integrity == Integrity::Broken) {
            Integrity::Broken
        } else if self.signatures.iter().any(|s| s.integrity == Integrity::Checking) {
            Integrity::Checking
        } else if !self.signatures.is_empty() && all(|i| matches!(i, Integrity::Valid { .. })) {
            let whole = self.signatures.iter().any(|s| s.integrity == Integrity::Valid { whole: true });
            Integrity::Valid { whole }
        } else {
            Integrity::Unknown
        }
    }

    /// "2 imza", "1 imza, 1 zaman damgası" gibi.
    pub fn summary(&self) -> String {
        let stamps = self.signatures.iter().filter(|s| s.timestamp).count();
        let sigs = self.signatures.len() - stamps;
        match (sigs, stamps) {
            (0, t) => format!("{t} zaman damgası"),
            (s, 0) => format!("{s} imza"),
            (s, t) => format!("{s} imza, {t} zaman damgası"),
        }
    }
}

/// Bir imzanın doğrulanması için gereken ham veri (iş parçacıkları arasında taşınır).
pub struct Check {
    ranges: Vec<(u64, u64)>,
    cms: Vec<u8>,
}

// ---------------------------------------------------------------------------
// Tarama (MuPDF belgesi üzerinde)
// ---------------------------------------------------------------------------

const MAX_FIELDS: usize = 4000;
const MAX_FIELD_DEPTH: usize = 32;

/// Belgedeki imza alanlarını okur. Sonuçtaki `Check` listesi imzalarla aynı sıradadır.
pub fn scan(doc: &Document) -> (ESign, Vec<Option<Check>>) {
    let mut esign = ESign::default();
    let mut checks = Vec::new();
    let Ok(pdf) = PdfDocument::try_from(doc.clone()) else { return (esign, checks) };
    let fields = pdf
        .catalog()
        .ok()
        .and_then(|c| c.get_dict("AcroForm").ok().flatten())
        .and_then(|a| a.get_dict("Fields").ok().flatten());
    let mut found = Vec::new();
    if let Some(fields) = fields {
        let mut seen = HashSet::new();
        let mut count = 0;
        collect_sig_fields(&fields, false, 0, &mut seen, &mut count, &mut found);
    }
    for field in found {
        match field.get_dict("V").ok().flatten().filter(|v| v.is_dict().unwrap_or(false)) {
            Some(v) => {
                let (sig, check) = read_signature(&v);
                esign.signatures.push(sig);
                checks.push(check);
            }
            None => esign.empty_fields += 1,
        }
    }
    (esign, checks)
}

fn name_of(obj: &PdfObject, key: &str) -> Option<String> {
    obj.get_dict(key).ok().flatten().and_then(|o| o.as_name().ok()).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Uçbirim imza alanlarını toplar. /T'li çocuklar ayrı alanlardır, /T'siz çocuklar ise
/// alanın sayfadaki görünümleridir (widget).
fn collect_sig_fields(
    list: &PdfObject,
    parent_sig: bool,
    depth: usize,
    seen: &mut HashSet<i32>,
    count: &mut usize,
    out: &mut Vec<PdfObject>,
) {
    let n = list.len().unwrap_or(0);
    for i in 0..n {
        if *count >= MAX_FIELDS {
            return;
        }
        let Ok(Some(field)) = list.get_array(i as i32) else { continue };
        let num = field.as_indirect().unwrap_or(0);
        if num > 0 && !seen.insert(num) {
            continue;
        }
        *count += 1;
        let is_sig = match name_of(&field, "FT") {
            Some(ft) => ft == "Sig",
            None => parent_sig,
        };
        let kids = field.get_dict("Kids").ok().flatten();
        let field_kids = kids.as_ref().filter(|k| {
            (0..k.len().unwrap_or(0)).any(|j| k.get_array(j as i32).ok().flatten().is_some_and(|c| c.get_dict("T").ok().flatten().is_some()))
        });
        match field_kids {
            Some(k) if depth < MAX_FIELD_DEPTH => collect_sig_fields(k, is_sig, depth + 1, seen, count, out),
            Some(_) => {}
            None if is_sig => out.push(field),
            None => {}
        }
    }
}

fn read_signature(v: &PdfObject) -> (Signature, Option<Check>) {
    let text = |key: &str| {
        v.get_dict(key).ok().flatten().and_then(|o| o.as_string().ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    let timestamp = name_of(v, "SubFilter").as_deref() == Some("ETSI.RFC3161") || name_of(v, "Type").as_deref() == Some("DocTimeStamp");
    let cms = v.get_dict("Contents").ok().flatten().and_then(|o| o.as_bytes().ok()).unwrap_or_default();
    let info = describe(&cms);
    let claimed = text("M").and_then(|m| parse_pdf_time(&m));
    // Zaman damgasında sunucunun yazdığı zaman, imzada imzacının beyanı (/M) önceliklidir.
    let time = if timestamp { info.time.or(claimed) } else { claimed.or(info.time) };
    let check = byte_range(v).filter(|_| !cms.is_empty()).map(|ranges| Check { ranges, cms });
    let sig = Signature {
        signer: info.signer.or_else(|| text("Name")),
        issuer: info.issuer,
        time,
        reason: text("Reason"),
        location: text("Location"),
        timestamp,
        integrity: if check.is_some() { Integrity::Checking } else { Integrity::Unknown },
    };
    (sig, check)
}

fn byte_range(v: &PdfObject) -> Option<Vec<(u64, u64)>> {
    let arr = v.get_dict("ByteRange").ok().flatten()?;
    let n = arr.len().ok()?;
    if n == 0 || n % 2 != 0 || n > 64 {
        return None;
    }
    let int = |i: usize| arr.get_array(i as i32).ok().flatten().and_then(|o| o.as_int().ok()).filter(|x| *x >= 0).map(|x| x as u64);
    (0..n).step_by(2).map(|i| Some((int(i)?, int(i + 1)?))).collect()
}

#[derive(Default)]
struct Described {
    signer: Option<String>,
    issuer: Option<String>,
    time: Option<SigTime>,
}

fn describe(cms: &[u8]) -> Described {
    let Some(sd) = SignedData::parse(cms) else { return Described::default() };
    let cert = sd.signer_cert();
    let signer = cert.and_then(|c| {
        name_attr(c.subject, oid::CN)
            .or_else(|| {
                let given = name_attr(c.subject, oid::GIVEN_NAME)?;
                Some(match name_attr(c.subject, oid::SURNAME) {
                    Some(s) => format!("{given} {s}"),
                    None => given,
                })
            })
            .or_else(|| name_attr(c.subject, oid::ORG))
    });
    let issuer = cert.and_then(|c| name_attr(c.issuer, oid::ORG).or_else(|| name_attr(c.issuer, oid::CN)));
    let own_tst = (sd.econtent_type == oid::TST_INFO).then(|| sd.econtent.as_deref().and_then(tst_info).and_then(|t| t.time)).flatten();
    let signing_time = sd.signer.signed_attrs.and_then(|a| attr(a, oid::SIGNING_TIME)).and_then(asn1_time);
    let token_time = sd
        .signer
        .unsigned_attrs
        .and_then(|a| attr(a, oid::SIG_TIMESTAMP))
        .and_then(|t| SignedData::parse(t.raw))
        .and_then(|ts| ts.econtent.as_deref().and_then(tst_info).and_then(|t| t.time));
    Described { signer, issuer, time: own_tst.or(signing_time).or(token_time) }
}

// ---------------------------------------------------------------------------
// Doğrulama (dosya baytları üzerinde)
// ---------------------------------------------------------------------------

/// Her imzanın bütünlüğünü denetler; sonuç `checks` ile aynı sıradadır.
pub fn verify(path: &Path, checks: &[Option<Check>]) -> Vec<Integrity> {
    let mut file = File::open(path).ok();
    let len = file.as_ref().and_then(|f| f.metadata().ok()).map(|m| m.len()).unwrap_or(0);
    checks
        .iter()
        .map(|c| match (c, file.as_mut()) {
            (Some(c), Some(f)) => verify_one(f, len, c).unwrap_or(Integrity::Unknown),
            _ => Integrity::Unknown,
        })
        .collect()
}

/// `None`: karar verilemedi. `Broken` yalnızca kesin uyuşmazlıkta döner.
fn verify_one(file: &mut File, len: u64, c: &Check) -> Option<Integrity> {
    // Aralıklar sıralı, örtüşmeyen ve dosyanın içinde olmalı.
    let mut end = 0u64;
    for &(start, n) in &c.ranges {
        if start < end || start.checked_add(n)? > len {
            return None;
        }
        end = start + n;
    }
    let whole = end == len || tail_is_blank(file, end, len);
    let sd = SignedData::parse(&c.cms)?;
    let cert = sd.signer_cert()?;
    let si = &sd.signer;
    let alg = HashAlg::from_oid(si.digest_oid)?;
    // İmzalanan içerik: ayrık imzada PDF baytları; zaman damgasında TSTInfo (o da PDF
    // baytlarının özetini taşır); eski adbe.pkcs7.sha1'de PDF baytlarının SHA-1 özeti.
    let content_digest = match sd.econtent.as_deref() {
        Some(tst) if sd.econtent_type == oid::TST_INFO => {
            let info = tst_info(tst)?;
            if hash_ranges(file, &c.ranges, HashAlg::from_oid(info.imprint_alg)?)? != info.imprint {
                return Some(Integrity::Broken);
            }
            alg.digest(tst)
        }
        Some(sha1_of_pdf) if sha1_of_pdf.len() == 20 => {
            if hash_ranges(file, &c.ranges, HashAlg::Sha1)? != sha1_of_pdf {
                return Some(Integrity::Broken);
            }
            alg.digest(sha1_of_pdf)
        }
        Some(_) => return None,
        None => hash_ranges(file, &c.ranges, alg)?,
    };
    let ok = match si.signed_attrs {
        Some(attrs) => {
            let md = attr(attrs, oid::MESSAGE_DIGEST).and_then(octets)?;
            if md != content_digest {
                return Some(Integrity::Broken);
            }
            // İmza, [0] IMPLICIT etiketi SET OF ile değiştirilmiş DER kodlaması üzerindedir.
            let mut data = attrs.raw.to_vec();
            data[0] = 0x31;
            let ok = verify_data(&cert, si, alg, &data)?;
            if !ok && !definite(&attrs, 0) {
                // BER kodlu özniteliklerin DER hâlini yeniden üretmiyoruz.
                return None;
            }
            ok
        }
        None => verify_digest(&cert, si, alg, &content_digest)?,
    };
    Some(if ok { Integrity::Valid { whole } } else { Integrity::Broken })
}

/// İmzalanan aralıktan sonra yalnızca birkaç boşluk/satır sonu varsa belge tamamen imzalıdır.
fn tail_is_blank(file: &mut File, from: u64, len: u64) -> bool {
    if len < from || len - from > 64 {
        return false;
    }
    let mut buf = vec![0; (len - from) as usize];
    file.seek(SeekFrom::Start(from)).is_ok()
        && file.read_exact(&mut buf).is_ok()
        && buf.iter().all(|b| matches!(b, b' ' | b'\r' | b'\n' | b'\t' | 0))
}

fn hash_ranges(file: &mut File, ranges: &[(u64, u64)], alg: HashAlg) -> Option<Vec<u8>> {
    let mut h = Hasher::new(alg);
    let mut buf = vec![0u8; 256 * 1024];
    for &(start, n) in ranges {
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut left = n;
        while left > 0 {
            let k = left.min(buf.len() as u64) as usize;
            file.read_exact(&mut buf[..k]).ok()?;
            h.update(&buf[..k]);
            left -= k as u64;
        }
    }
    Some(h.finish())
}

/// İmzalı öznitelikleri doğrular: imza algoritmasının belirttiği özet ve CMS özet algoritması denenir.
fn verify_data(cert: &Cert, si: &SignerInfo, alg: HashAlg, data: &[u8]) -> Option<bool> {
    let mut supported = false;
    let mut tried = Vec::new();
    for h in [sig_alg_hash(si.sig_alg), Some(alg)].into_iter().flatten() {
        if tried.contains(&h) {
            continue;
        }
        tried.push(h);
        match verify_digest(cert, si, h, &h.digest(data)) {
            Some(true) => return Some(true),
            Some(false) => supported = true,
            None => {}
        }
    }
    supported.then_some(false)
}

/// Özeti (`digest`, `h` ile alınmış) sertifikanın açık anahtarıyla doğrular. `None`: desteklenmiyor.
fn verify_digest(cert: &Cert, si: &SignerInfo, h: HashAlg, digest: &[u8]) -> Option<bool> {
    let sig_oid = alg_oid(si.sig_alg)?;
    let mut key = cert.spki.children();
    let key_alg = key.next()?;
    let key_oid = alg_oid(key_alg)?;
    // BIT STRING: ilk bayt kullanılmayan bit sayısı.
    let key_bits = key.next().filter(|t| t.tag == 0x03)?.body.get(1..)?;
    if oid::RSA_SIGS.contains(&sig_oid) || sig_oid == oid::RSA_PSS {
        if key_oid != oid::RSA && key_oid != oid::RSA_PSS {
            return None;
        }
        let key = rsa_key(key_bits)?;
        let sig = left_pad(&si.signature, key.size())?;
        if sig_oid == oid::RSA_PSS {
            let (_, salt) = pss_params(si.sig_alg);
            return Some(verify_pss(&key, h, salt, digest, &sig));
        }
        // PKCS#1 v1.5: DigestInfo, algoritma parametresi NULL'lı ya da NULL'sız olabilir.
        let ok = [true, false].iter().any(|&null| key.verify(Pkcs1v15Sign::new_unprefixed(), &digest_info(h, digest, null), &sig).is_ok());
        return Some(ok);
    }
    if oid::ECDSA_SIGS.contains(&sig_oid) || sig_oid == oid::EC_KEY {
        if key_oid != oid::EC_KEY {
            return None;
        }
        use p256::ecdsa::signature::hazmat::PrehashVerifier;
        let curve = key_alg.children().nth(1).filter(|t| t.tag == 0x06)?.body;
        if curve == oid::P256 {
            let vk = p256::ecdsa::VerifyingKey::from_sec1_bytes(key_bits).ok()?;
            let sig = p256::ecdsa::Signature::from_slice(&ecdsa_rs(&si.signature, 32)?).ok()?;
            return Some(vk.verify_prehash(digest, &sig).is_ok());
        }
        if curve == oid::P384 {
            let vk = p384::ecdsa::VerifyingKey::from_sec1_bytes(key_bits).ok()?;
            let sig = p384::ecdsa::Signature::from_slice(&ecdsa_rs(&si.signature, 48)?).ok()?;
            return Some(vk.verify_prehash(digest, &sig).is_ok());
        }
    }
    None
}

fn rsa_key(bits: &[u8]) -> Option<RsaPublicKey> {
    let (seq, _) = tlv(bits)?;
    let mut f = seq.children();
    let n = f.next().filter(|t| t.tag == 0x02)?.body;
    let e = f.next().filter(|t| t.tag == 0x02)?.body;
    RsaPublicKey::new_with_max_size(BigUint::from_bytes_be(n), BigUint::from_bytes_be(e), 16384).ok()
}

/// İmzayı anahtar uzunluğuna tamamlar (bazı imzacılar baştaki sıfır baytı atar).
fn left_pad(sig: &[u8], k: usize) -> Option<Vec<u8>> {
    let sig = strip_zeros(sig);
    if sig.len() > k {
        return None;
    }
    let mut out = vec![0; k - sig.len()];
    out.extend_from_slice(sig);
    Some(out)
}

fn verify_pss(key: &RsaPublicKey, h: HashAlg, salt: usize, digest: &[u8], sig: &[u8]) -> bool {
    let scheme = match h {
        HashAlg::Sha1 => Pss::new_with_salt::<Sha1>(salt),
        HashAlg::Sha224 => Pss::new_with_salt::<Sha224>(salt),
        HashAlg::Sha256 => Pss::new_with_salt::<Sha256>(salt),
        HashAlg::Sha384 => Pss::new_with_salt::<Sha384>(salt),
        HashAlg::Sha512 => Pss::new_with_salt::<Sha512>(salt),
    };
    key.verify(scheme, digest, sig).is_ok()
}

/// RSASSA-PSS parametreleri: (özet, tuz uzunluğu); varsayılanlar SHA-1 ve 20 (RFC 4055).
fn pss_params(sig_alg: Tlv) -> (Option<HashAlg>, usize) {
    let mut hash = Some(HashAlg::Sha1);
    let mut salt = 20;
    if let Some(params) = sig_alg.children().nth(1).filter(|t| t.tag == 0x30) {
        for f in params.children() {
            match f.tag {
                0xA0 => hash = f.first().and_then(alg_oid).and_then(HashAlg::from_oid),
                0xA2 => {
                    if let Some(n) = f.first().filter(|t| t.tag == 0x02) {
                        salt = strip_zeros(n.body).iter().take(4).fold(0usize, |a, b| (a << 8) | *b as usize);
                    }
                }
                _ => {}
            }
        }
    }
    (hash, salt)
}

fn sig_alg_hash(sig_alg: Tlv) -> Option<HashAlg> {
    let o = alg_oid(sig_alg)?;
    if o == oid::RSA_PSS {
        return pss_params(sig_alg).0;
    }
    [
        (oid::SHA1_RSA, HashAlg::Sha1),
        (oid::SHA224_RSA, HashAlg::Sha224),
        (oid::SHA256_RSA, HashAlg::Sha256),
        (oid::SHA384_RSA, HashAlg::Sha384),
        (oid::SHA512_RSA, HashAlg::Sha512),
        (oid::ECDSA_SHA1, HashAlg::Sha1),
        (oid::ECDSA_SHA224, HashAlg::Sha224),
        (oid::ECDSA_SHA256, HashAlg::Sha256),
        (oid::ECDSA_SHA384, HashAlg::Sha384),
        (oid::ECDSA_SHA512, HashAlg::Sha512),
    ]
    .into_iter()
    .find(|(id, _)| *id == o)
    .map(|(_, h)| h)
}

/// DigestInfo ::= SEQUENCE { AlgorithmIdentifier, OCTET STRING }
fn digest_info(h: HashAlg, digest: &[u8], null: bool) -> Vec<u8> {
    let mut alg = der(0x06, h.oid());
    if null {
        alg.extend_from_slice(&[0x05, 0x00]);
    }
    let mut body = der(0x30, &alg);
    body.extend(der(0x04, digest));
    der(0x30, &body)
}

/// ECDSA imzası (DER: SEQUENCE { r, s }) → r‖s, her biri alan uzunluğunda.
fn ecdsa_rs(sig: &[u8], size: usize) -> Option<Vec<u8>> {
    let (seq, _) = tlv(sig)?;
    let mut f = seq.children();
    let mut out = Vec::with_capacity(size * 2);
    for _ in 0..2 {
        let n = strip_zeros(f.next().filter(|t| t.tag == 0x02)?.body);
        if n.len() > size {
            return None;
        }
        out.resize(out.len() + size - n.len(), 0);
        out.extend_from_slice(n);
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Özet algoritmaları
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HashAlg {
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

const HASHES: [(HashAlg, &[u8]); 5] = [
    (HashAlg::Sha1, oid::SHA1),
    (HashAlg::Sha224, oid::SHA224),
    (HashAlg::Sha256, oid::SHA256),
    (HashAlg::Sha384, oid::SHA384),
    (HashAlg::Sha512, oid::SHA512),
];

impl HashAlg {
    fn from_oid(o: &[u8]) -> Option<HashAlg> {
        HASHES.iter().find(|(_, id)| *id == o).map(|(h, _)| *h)
    }

    fn oid(self) -> &'static [u8] {
        HASHES.iter().find(|(h, _)| *h == self).map(|(_, id)| *id).unwrap_or_default()
    }

    fn digest(self, data: &[u8]) -> Vec<u8> {
        let mut h = Hasher::new(self);
        h.update(data);
        h.finish()
    }
}

enum Hasher {
    Sha1(Sha1),
    Sha224(Sha224),
    Sha256(Sha256),
    Sha384(Sha384),
    Sha512(Sha512),
}

impl Hasher {
    fn new(alg: HashAlg) -> Hasher {
        match alg {
            HashAlg::Sha1 => Hasher::Sha1(Sha1::new()),
            HashAlg::Sha224 => Hasher::Sha224(Sha224::new()),
            HashAlg::Sha256 => Hasher::Sha256(Sha256::new()),
            HashAlg::Sha384 => Hasher::Sha384(Sha384::new()),
            HashAlg::Sha512 => Hasher::Sha512(Sha512::new()),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Sha1(h) => h.update(data),
            Hasher::Sha224(h) => h.update(data),
            Hasher::Sha256(h) => h.update(data),
            Hasher::Sha384(h) => h.update(data),
            Hasher::Sha512(h) => h.update(data),
        }
    }

    fn finish(self) -> Vec<u8> {
        match self {
            Hasher::Sha1(h) => h.finalize().to_vec(),
            Hasher::Sha224(h) => h.finalize().to_vec(),
            Hasher::Sha256(h) => h.finalize().to_vec(),
            Hasher::Sha384(h) => h.finalize().to_vec(),
            Hasher::Sha512(h) => h.finalize().to_vec(),
        }
    }
}

// ---------------------------------------------------------------------------
// CMS (PKCS#7) ve X.509
// ---------------------------------------------------------------------------

struct SignedData<'a> {
    econtent_type: &'a [u8],
    econtent: Option<Vec<u8>>,
    certs: Vec<Tlv<'a>>,
    signer: SignerInfo<'a>,
}

struct SignerInfo<'a> {
    sid: Sid<'a>,
    digest_oid: &'a [u8],
    signed_attrs: Option<Tlv<'a>>,
    sig_alg: Tlv<'a>,
    signature: Vec<u8>,
    unsigned_attrs: Option<Tlv<'a>>,
}

enum Sid<'a> {
    IssuerSerial { issuer: &'a [u8], serial: &'a [u8] },
    KeyId(&'a [u8]),
}

#[derive(Clone, Copy)]
struct Cert<'a> {
    serial: &'a [u8],
    issuer: Tlv<'a>,
    subject: Tlv<'a>,
    spki: Tlv<'a>,
    key_id: Option<&'a [u8]>,
}

impl<'a> SignedData<'a> {
    fn parse(cms: &'a [u8]) -> Option<SignedData<'a>> {
        let (ci, _) = tlv(cms)?;
        let mut it = ci.children();
        let ct = it.next().filter(|t| t.tag == 0x06)?;
        if ci.tag != 0x30 || ct.body != oid::SIGNED_DATA {
            return None;
        }
        let sd = it.next().filter(|t| t.tag == 0xA0)?.first()?;
        let mut f = sd.children();
        let _version = f.next()?;
        let _digest_algs = f.next()?;
        let mut eci = f.next()?.children();
        let econtent_type = eci.next().filter(|t| t.tag == 0x06)?.body;
        let econtent = eci.next().filter(|t| t.tag == 0xA0).and_then(|w| w.first()).and_then(octets);
        let mut certs = Vec::new();
        let mut next = f.next()?;
        if next.tag == 0xA0 {
            certs = next.children().filter(|c| c.tag == 0x30).collect();
            next = f.next()?;
        }
        if next.tag == 0xA1 {
            next = f.next()?;
        }
        if next.tag != 0x31 {
            return None;
        }
        let signer = SignerInfo::parse(next.first()?)?;
        Some(SignedData { econtent_type, econtent, certs, signer })
    }

    /// İmzacının sertifikası: düzenleyen + seri no, yoksa tek eşleşen seri no ya da anahtar kimliği.
    fn signer_cert(&self) -> Option<Cert<'a>> {
        let certs: Vec<Cert<'a>> = self.certs.iter().filter_map(|c| Cert::parse(*c)).collect();
        match self.signer.sid {
            Sid::IssuerSerial { issuer, serial } => {
                certs.iter().find(|c| c.issuer.raw == issuer && strip_zeros(c.serial) == strip_zeros(serial)).copied().or_else(|| {
                    let mut same = certs.iter().filter(|c| strip_zeros(c.serial) == strip_zeros(serial));
                    match (same.next(), same.next()) {
                        (Some(c), None) => Some(*c),
                        _ => None,
                    }
                })
            }
            Sid::KeyId(id) => certs.iter().find(|c| c.key_id == Some(id)).copied(),
        }
    }
}

impl<'a> SignerInfo<'a> {
    fn parse(si: Tlv<'a>) -> Option<SignerInfo<'a>> {
        let mut f = si.children();
        let _version = f.next()?;
        let sid = f.next()?;
        let sid = match sid.tag {
            0x30 => {
                let mut p = sid.children();
                let issuer = p.next().filter(|t| t.tag == 0x30)?.raw;
                let serial = p.next().filter(|t| t.tag == 0x02)?.body;
                Sid::IssuerSerial { issuer, serial }
            }
            0x80 => Sid::KeyId(sid.body),
            _ => return None,
        };
        let digest_oid = alg_oid(f.next()?)?;
        let mut next = f.next()?;
        let signed_attrs = if next.tag == 0xA0 {
            let a = next;
            next = f.next()?;
            Some(a)
        } else {
            None
        };
        let sig_alg = next;
        let signature = octets(f.next()?)?;
        let unsigned_attrs = f.next().filter(|t| t.tag == 0xA1);
        Some(SignerInfo { sid, digest_oid, signed_attrs, sig_alg, signature, unsigned_attrs })
    }
}

impl<'a> Cert<'a> {
    fn parse(c: Tlv<'a>) -> Option<Cert<'a>> {
        let tbs = c.first().filter(|t| t.tag == 0x30)?;
        let mut f = tbs.children();
        let mut x = f.next()?;
        if x.tag == 0xA0 {
            x = f.next()?;
        }
        if x.tag != 0x02 {
            return None;
        }
        let serial = x.body;
        let _sig_alg = f.next()?;
        let issuer = f.next().filter(|t| t.tag == 0x30)?;
        let _validity = f.next()?;
        let subject = f.next().filter(|t| t.tag == 0x30)?;
        let spki = f.next().filter(|t| t.tag == 0x30)?;
        let key_id = f.find(|t| t.tag == 0xA3).and_then(|e| e.first()).and_then(|exts| {
            exts.children().find_map(|ext| {
                let mut p = ext.children();
                p.next().filter(|t| t.tag == 0x06 && t.body == oid::SKI)?;
                let value = p.find(|t| t.tag == 0x04)?;
                tlv(value.body).map(|(t, _)| t).filter(|t| t.tag == 0x04).map(|t| t.body)
            })
        });
        Some(Cert { serial, issuer, subject, spki, key_id })
    }
}

struct TstInfo<'a> {
    imprint_alg: &'a [u8],
    imprint: &'a [u8],
    time: Option<SigTime>,
}

/// RFC 3161 TSTInfo: damgalanan özet ve zaman.
fn tst_info(econtent: &[u8]) -> Option<TstInfo<'_>> {
    let (t, _) = tlv(econtent)?;
    let mut f = t.children();
    let _version = f.next()?;
    let _policy = f.next()?;
    let mut imprint = f.next()?.children();
    let imprint_alg = alg_oid(imprint.next()?)?;
    let imprint = imprint.next().filter(|t| t.tag == 0x04)?.body;
    let _serial = f.next()?;
    let time = f.next().and_then(asn1_time);
    Some(TstInfo { imprint_alg, imprint, time })
}

/// Öznitelik kümesinde `id` kimlikli özniteliğin ilk değeri.
fn attr<'a>(attrs: Tlv<'a>, id: &[u8]) -> Option<Tlv<'a>> {
    attrs.children().find_map(|a| {
        let mut p = a.children();
        let t = p.next()?;
        if t.tag == 0x06 && t.body == id {
            p.next()?.first()
        } else {
            None
        }
    })
}

fn alg_oid(t: Tlv<'_>) -> Option<&[u8]> {
    t.first().filter(|o| o.tag == 0x06).map(|o| o.body)
}

/// DER sertifikanın sahibinin kurumu (yoksa ortak adı).
pub fn cert_org(der: &[u8]) -> Option<String> {
    let cert = Cert::parse(tlv(der)?.0)?;
    name_attr(cert.subject, oid::ORG).or_else(|| name_attr(cert.subject, oid::CN))
}

/// Ayırt edici addaki (Name) `id` özniteliği (CN, O…).
fn name_attr(name: Tlv, id: &[u8]) -> Option<String> {
    name.children()
        .flat_map(|rdn| rdn.children())
        .find_map(|atv| {
            let mut p = atv.children();
            let t = p.next()?;
            if t.tag == 0x06 && t.body == id {
                dir_string(p.next()?)
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn dir_string(t: Tlv) -> Option<String> {
    let b = t.body;
    match t.tag {
        0x0C => Some(String::from_utf8_lossy(b).into_owned()),
        // Printable/IA5/Visible/Teletex: çoğunlukla ASCII; UTF-8 değilse Latin-1 say.
        0x13 | 0x14 | 0x16 | 0x1A => Some(std::str::from_utf8(b).map(str::to_string).unwrap_or_else(|_| b.iter().map(|&c| c as char).collect())),
        0x1E => {
            let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            Some(String::from_utf16_lossy(&units))
        }
        0x1C => Some(b.chunks_exact(4).filter_map(|c| char::from_u32(u32::from_be_bytes([c[0], c[1], c[2], c[3]]))).collect()),
        _ => None,
    }
}

/// OCTET STRING içeriği (BER'de parçalı/oluşturulmuş da olabilir).
fn octets(t: Tlv) -> Option<Vec<u8>> {
    match t.tag {
        0x04 => Some(t.body.to_vec()),
        0x24 => {
            let mut out = Vec::new();
            for c in t.children() {
                out.extend(octets(c)?);
            }
            Some(out)
        }
        _ => None,
    }
}

fn strip_zeros(b: &[u8]) -> &[u8] {
    let n = b.iter().take_while(|&&x| x == 0).count();
    &b[n..]
}

// ---------------------------------------------------------------------------
// Zamanlar
// ---------------------------------------------------------------------------

fn digits(s: &str, at: usize, n: usize) -> Option<u32> {
    s.get(at..at + n).filter(|d| d.bytes().all(|c| c.is_ascii_digit()))?.parse().ok()
}

/// "+03'00'", "+0300", "Z" → dakika.
fn parse_offset(tz: &str) -> Option<i32> {
    let sign = match tz.chars().next()? {
        'Z' | 'z' => return Some(0),
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let d: String = tz[1..].chars().filter(char::is_ascii_digit).collect();
    let h: i32 = d.get(0..2)?.parse().ok()?;
    let m: i32 = d.get(2..4).and_then(|m| m.parse().ok()).unwrap_or(0);
    Some(sign * (h * 60 + m))
}

/// PDF tarihi: "D:YYYYMMDDHHmmSS+HH'mm'" (yıldan sonraki alanlar isteğe bağlı).
fn parse_pdf_time(s: &str) -> Option<SigTime> {
    let s = s.trim().trim_start_matches("D:");
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    SigTime {
        year: digits(s, 0, 4)? as i32,
        month: digits(s, 4, 2).unwrap_or(1),
        day: digits(s, 6, 2).unwrap_or(1),
        hour: digits(s, 8, 2).unwrap_or(0),
        minute: digits(s, 10, 2).unwrap_or(0),
        second: digits(s, 12, 2).unwrap_or(0),
        offset: parse_offset(&s[n..]),
    }
    .checked()
}

/// ASN.1 UTCTime (YYMMDDHHMM[SS]Z) ya da GeneralizedTime (YYYYMMDDHH[MM[SS[.f]]][Z|±hhmm]).
fn asn1_time(t: Tlv) -> Option<SigTime> {
    let s = std::str::from_utf8(t.body).ok()?;
    let (year, rest) = match t.tag {
        0x17 => {
            let yy = digits(s, 0, 2)? as i32;
            (if yy < 50 { 2000 + yy } else { 1900 + yy }, &s[2..])
        }
        0x18 => (digits(s, 0, 4)? as i32, &s[4..]),
        _ => return None,
    };
    let tail = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ',');
    SigTime {
        year,
        month: digits(rest, 0, 2)?,
        day: digits(rest, 2, 2)?,
        hour: digits(rest, 4, 2)?,
        minute: digits(rest, 6, 2).unwrap_or(0),
        second: digits(rest, 8, 2).unwrap_or(0),
        offset: parse_offset(tail),
    }
    .checked()
}

// ---------------------------------------------------------------------------
// Küçük DER/BER okuyucu
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Tlv<'a> {
    tag: u8,
    /// İçerik baytları.
    body: &'a [u8],
    /// Başlık dahil tüm öğe.
    raw: &'a [u8],
}

const MAX_DEPTH: usize = 48;

fn tlv(input: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    tlv_at(input, 0)
}

fn tlv_at(input: &[u8], depth: usize) -> Option<(Tlv<'_>, &[u8])> {
    if depth > MAX_DEPTH {
        return None;
    }
    let tag = *input.first()?;
    // Çok baytlı etiketler CMS/X.509'da kullanılmaz.
    if tag & 0x1F == 0x1F {
        return None;
    }
    let first = *input.get(1)? as usize;
    let (hdr, len) = match first {
        0..=0x7F => (2, Some(first)),
        0x80 => (2, None),
        _ => {
            let n = first & 0x7F;
            if n > 4 {
                return None;
            }
            let bytes = input.get(2..2 + n)?;
            (2 + n, Some(bytes.iter().fold(0usize, |l, b| (l << 8) | *b as usize)))
        }
    };
    match len {
        Some(len) => {
            let end = hdr.checked_add(len)?;
            let body = input.get(hdr..end)?;
            Some((Tlv { tag, body, raw: &input[..end] }, &input[end..]))
        }
        None => {
            // BER belirsiz uzunluk: içerik iki sıfır bayta (EOC) kadar sürer.
            if tag & 0x20 == 0 {
                return None;
            }
            let mut rest = &input[hdr..];
            while !rest.starts_with(&[0, 0]) {
                rest = tlv_at(rest, depth + 1)?.1;
            }
            let body_end = input.len() - rest.len();
            Some((Tlv { tag, body: &input[hdr..body_end], raw: &input[..body_end + 2] }, &input[body_end + 2..]))
        }
    }
}

struct Children<'a>(&'a [u8]);

impl<'a> Iterator for Children<'a> {
    type Item = Tlv<'a>;

    fn next(&mut self) -> Option<Tlv<'a>> {
        let (t, rest) = tlv(self.0)?;
        self.0 = rest;
        Some(t)
    }
}

impl<'a> Tlv<'a> {
    fn children(&self) -> Children<'a> {
        Children(if self.tag & 0x20 != 0 { self.body } else { &[] })
    }

    fn first(&self) -> Option<Tlv<'a>> {
        self.children().next()
    }
}

/// Öğe ve tüm alt öğeleri belirli uzunluklu mu (DER mi)?
fn definite(t: &Tlv, depth: usize) -> bool {
    if depth > MAX_DEPTH || t.raw.get(1) == Some(&0x80) {
        return false;
    }
    t.tag & 0x20 == 0 || t.children().all(|c| definite(&c, depth + 1))
}

/// Kısa DER öğesi üretir (DigestInfo için).
fn der(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    match body.len() {
        n @ 0..=0x7F => out.push(n as u8),
        n @ 0x80..=0xFF => out.extend_from_slice(&[0x81, n as u8]),
        n => out.extend_from_slice(&[0x82, (n >> 8) as u8, n as u8]),
    }
    out.extend_from_slice(body);
    out
}

/// Nesne kimlikleri (DER içerik baytları).
mod oid {
    pub const SIGNED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];
    pub const TST_INFO: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x04];
    pub const MESSAGE_DIGEST: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x04];
    pub const SIGNING_TIME: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x05];
    pub const SIG_TIMESTAMP: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x0E];

    pub const SHA1: &[u8] = &[0x2B, 0x0E, 0x03, 0x02, 0x1A];
    pub const SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
    pub const SHA384: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02];
    pub const SHA512: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03];
    pub const SHA224: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x04];

    pub const RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
    pub const RSA_PSS: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0A];
    pub const SHA1_RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x05];
    pub const SHA256_RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
    pub const SHA384_RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C];
    pub const SHA512_RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0D];
    pub const SHA224_RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0E];
    pub const RSA_SIGS: &[&[u8]] = &[RSA, SHA1_RSA, SHA224_RSA, SHA256_RSA, SHA384_RSA, SHA512_RSA];

    pub const EC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
    pub const ECDSA_SHA1: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x01];
    pub const ECDSA_SHA224: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x01];
    pub const ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
    pub const ECDSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];
    pub const ECDSA_SHA512: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x04];
    pub const ECDSA_SIGS: &[&[u8]] = &[ECDSA_SHA1, ECDSA_SHA224, ECDSA_SHA256, ECDSA_SHA384, ECDSA_SHA512];
    pub const P256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
    pub const P384: &[u8] = &[0x2B, 0x81, 0x04, 0x00, 0x22];

    pub const CN: &[u8] = &[0x55, 0x04, 0x03];
    pub const SURNAME: &[u8] = &[0x55, 0x04, 0x04];
    pub const ORG: &[u8] = &[0x55, 0x04, 0x0A];
    pub const GIVEN_NAME: &[u8] = &[0x55, 0x04, 0x2A];
    pub const SKI: &[u8] = &[0x55, 0x1D, 0x0E];
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noktalı gösterimi DER içerik baytlarına çevirir (sabitleri sınamak için).
    fn encode(dotted: &str) -> Vec<u8> {
        let arcs: Vec<u64> = dotted.split('.').map(|a| a.parse().unwrap()).collect();
        let mut out = vec![(arcs[0] * 40 + arcs[1]) as u8];
        for &a in &arcs[2..] {
            let mut chunk = vec![(a & 0x7F) as u8];
            let mut v = a >> 7;
            while v > 0 {
                chunk.push((v & 0x7F) as u8 | 0x80);
                v >>= 7;
            }
            chunk.reverse();
            out.extend(chunk);
        }
        out
    }

    #[test]
    fn oids() {
        for (bytes, dotted) in [
            (oid::SIGNED_DATA, "1.2.840.113549.1.7.2"),
            (oid::TST_INFO, "1.2.840.113549.1.9.16.1.4"),
            (oid::MESSAGE_DIGEST, "1.2.840.113549.1.9.4"),
            (oid::SIGNING_TIME, "1.2.840.113549.1.9.5"),
            (oid::SIG_TIMESTAMP, "1.2.840.113549.1.9.16.2.14"),
            (oid::SHA1, "1.3.14.3.2.26"),
            (oid::SHA256, "2.16.840.1.101.3.4.2.1"),
            (oid::SHA384, "2.16.840.1.101.3.4.2.2"),
            (oid::SHA512, "2.16.840.1.101.3.4.2.3"),
            (oid::SHA224, "2.16.840.1.101.3.4.2.4"),
            (oid::RSA, "1.2.840.113549.1.1.1"),
            (oid::RSA_PSS, "1.2.840.113549.1.1.10"),
            (oid::SHA1_RSA, "1.2.840.113549.1.1.5"),
            (oid::SHA256_RSA, "1.2.840.113549.1.1.11"),
            (oid::SHA384_RSA, "1.2.840.113549.1.1.12"),
            (oid::SHA512_RSA, "1.2.840.113549.1.1.13"),
            (oid::SHA224_RSA, "1.2.840.113549.1.1.14"),
            (oid::EC_KEY, "1.2.840.10045.2.1"),
            (oid::ECDSA_SHA1, "1.2.840.10045.4.1"),
            (oid::ECDSA_SHA224, "1.2.840.10045.4.3.1"),
            (oid::ECDSA_SHA256, "1.2.840.10045.4.3.2"),
            (oid::ECDSA_SHA384, "1.2.840.10045.4.3.3"),
            (oid::ECDSA_SHA512, "1.2.840.10045.4.3.4"),
            (oid::P256, "1.2.840.10045.3.1.7"),
            (oid::P384, "1.3.132.0.34"),
            (oid::CN, "2.5.4.3"),
            (oid::SURNAME, "2.5.4.4"),
            (oid::ORG, "2.5.4.10"),
            (oid::GIVEN_NAME, "2.5.4.42"),
            (oid::SKI, "2.5.29.14"),
        ] {
            assert_eq!(bytes, encode(dotted).as_slice(), "{dotted}");
        }
    }

    #[test]
    fn times() {
        let t = parse_pdf_time("D:20261018014936+02'00'").unwrap();
        assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second, t.offset), (2026, 10, 18, 1, 49, 36, Some(120)));
        let t = parse_pdf_time("D:2026101801").unwrap();
        assert_eq!((t.hour, t.minute, t.offset), (1, 0, None));
        assert!(parse_pdf_time("D:20261340").is_none());
        let utc = Tlv { tag: 0x17, body: b"261018094129Z", raw: b"" };
        let t = asn1_time(utc).unwrap();
        assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second, t.offset), (2026, 10, 18, 9, 41, 29, Some(0)));
        let gen = Tlv { tag: 0x18, body: b"20261018094129.123+0300", raw: b"" };
        assert_eq!(asn1_time(gen).unwrap().offset, Some(180));
    }

    #[test]
    fn ber_indefinite() {
        // SEQUENCE (belirsiz) { INTEGER 5, OCTET STRING (oluşturulmuş, belirsiz) { "ab", "c" } }
        let data = [0x30, 0x80, 0x02, 0x01, 0x05, 0x24, 0x80, 0x04, 0x02, b'a', b'b', 0x04, 0x01, b'c', 0x00, 0x00, 0x00, 0x00, 0xFF];
        let (t, rest) = tlv(&data).unwrap();
        assert_eq!(rest, &[0xFF]);
        assert!(!definite(&t, 0));
        let kids: Vec<_> = t.children().collect();
        assert_eq!(kids.len(), 2);
        assert_eq!(octets(kids[1]).unwrap(), b"abc");
    }

    #[test]
    fn digest_info_matches_pkcs1_prefix() {
        // RFC 8017 §9.2'deki SHA-256 öneki.
        let prefix = [0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20];
        let di = digest_info(HashAlg::Sha256, &[0u8; 32], true);
        assert_eq!(&di[..prefix.len()], &prefix);
        assert_eq!(di.len(), prefix.len() + 32);
    }
}
