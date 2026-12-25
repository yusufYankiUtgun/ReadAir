//! Bellek içi Typst dünyası.
//!
//! Typst diske hiç erişmez: ana kaynak, gömülü paketler (mitex, xarrow) ve
//! dönüştürücünün eklediği sanal dosyalar (resimler) bellekten sunulur.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{LazyLock, OnceLock};

use rayon::prelude::*;
use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::DiagSpan;
use typst_layout::PagedDocument;
use typst::syntax::package::PackageSpec;
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World, WorldExt};
use typst_kit::fonts::FontStore;

static LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));
static FONTS: OnceLock<FontStore> = OnceLock::new();

/// Gömülü (Typst ile gelen) ve sistemdeki yazı tipleri. İlk kullanımda bir kez okunur;
/// yazı tiplerinin kendisi ancak kullanıldıklarında belleğe yüklenir.
fn fonts() -> &'static FontStore {
    FONTS.get_or_init(crate::fonts::store)
}

/// Bu aile adında bir yazı tipi kurulu mu (gömülüler dahil)?
pub fn font_installed(family: &str) -> bool {
    fonts().book().contains_family(&family.to_lowercase())
}

/// Typst'in `top-edge: "ascender"`, `bottom-edge: "descender"` ile kurduğu satır kutusunun
/// yüksekliği (em). Yazı tipine göre değişir: Carlito 1.0, Liberation Serif ~0.91.
pub fn line_box(family: &str) -> Option<f32> {
    let index = fonts().book().select(&family.to_lowercase(), typst::text::FontVariant::default())?;
    let variant = typst::text::FontVariant::default();
    let font = fonts().font(index)?.instantiate(variant, typst::layout::Abs::pt(12.0), &typst::text::FontVariations::default());
    let m = font.metrics();
    Some((m.ascender.get() - m.descender.get()) as f32)
}

/// Yazı tiplerini önceden tarar (uygulama boştayken çağrılabilir).
pub fn warm_up() {
    let _ = fonts();
}

const MITEX: &[(&str, &str)] = &[
    (
        "typst.toml",
        "[package]\nname = \"mitex\"\nversion = \"0.2.4\"\nentrypoint = \"specs/mod.typ\"\n",
    ),
    ("specs/mod.typ", include_str!("../assets/typst/mitex/specs/mod.typ")),
    ("specs/prelude.typ", include_str!("../assets/typst/mitex/specs/prelude.typ")),
    ("specs/latex/standard.typ", include_str!("../assets/typst/mitex/specs/latex/standard.typ")),
];
const XARROW: &[(&str, &str)] = &[
    (
        "typst.toml",
        "[package]\nname = \"xarrow\"\nversion = \"0.2.0\"\nentrypoint = \"lib.typ\"\n",
    ),
    ("lib.typ", include_str!("../assets/typst/xarrow/lib.typ")),
];

fn package_file(spec: &PackageSpec, path: &str) -> Option<&'static str> {
    let files = match (spec.namespace.as_str(), spec.name.as_str()) {
        ("readair", "mitex") => MITEX,
        ("preview", "xarrow") => XARROW,
        _ => return None,
    };
    files.iter().find(|(p, _)| *p == path).map(|(_, s)| *s)
}

/// Gömülü mitex paketinin Typst içinden içe aktarma yolu.
pub const MITEX_IMPORT: &str = "@readair/mitex:0.2.4";

pub struct DocWorld {
    main: FileId,
    source: Source,
    parts: HashMap<FileId, Source>,
    files: HashMap<FileId, Bytes>,
}

impl DocWorld {
    pub fn new(text: String) -> Self {
        let main = FileId::unique(project_path("main.typ"));
        Self { main, source: Source::new(main, text), parts: HashMap::new(), files: HashMap::new() }
    }

    /// Önceden ayrıştırılmış parçaları (`part_source`) sırayla içeren belge. İlk parça ayarlardır ve
    /// ana kaynağa yazılır ki hepsine uygulansın.
    pub fn from_parts(parts: impl IntoIterator<Item = Source>) -> Self {
        let mut parts = parts.into_iter();
        let mut text = parts.next().map(|s| s.text().to_string()).unwrap_or_default();
        let parts: HashMap<FileId, Source> = parts.map(|s| (s.id(), s)).collect();
        for n in 1..=parts.len() {
            text.push_str(&format!("#include \"/{}\"\n", part_name(n)));
        }
        Self { parts, ..Self::new(text) }
    }

    /// Belgeyi derleyip PDF'e yazar.
    pub fn finish(self) -> Result<crate::Converted, String> {
        self.prepare_parts();
        let result = match self.compile() {
            Ok(doc) => {
                let pdf = to_pdf(&doc);
                // Dizilmiş belgeyi ve kaynağı parça parça boşaltmak PPTX'te ~20 ms sürüyordu; dönüştürücü
                // süreç zaten birazdan kapanıyor.
                std::mem::forget(doc);
                pdf.map(|pdf| crate::Converted { pdf, warnings: Vec::new() })
            }
            Err(errors) => Err(errors.into_iter().map(|e| e.0).collect::<Vec<_>>().join("; ")),
        };
        std::mem::forget(self);
        result
    }

    /// Ana kaynaktan `/name` yoluyla erişilebilen bir bellek dosyası ekler.
    pub fn add_file(&mut self, name: &str, data: Vec<u8>) {
        let id = FileId::new(project_path(name));
        self.files.insert(id, Bytes::new(data));
    }

    /// Parçaları (slaytları) aynı anda değerlendirir. Typst bu sonucu hatırlar; ana kaynak onları
    /// sırayla içerirken hazır bulur. Hata ve uyarılar asıl derlemede yeniden üretilir.
    fn prepare_parts(&self) {
        use typst::comemo::Track;
        let world: &(dyn World + Sync) = self;
        self.parts.par_iter().for_each(|(_, source)| {
            let world: &dyn World = world;
            let _ = typst_eval::eval(
                world.track(),
                &LIBRARY,
                typst::engine::Traced::default().track(),
                typst::engine::Sink::new().track_mut(),
                typst::engine::Route::default().track(),
                source,
            );
        });
    }

    pub fn text(&self) -> &str {
        self.source.text()
    }

    pub fn set_text(&mut self, text: String) {
        self.source = Source::new(self.main, text);
    }

    /// Belgeyi derler; hatalarda ana kaynaktaki bayt aralıklarını da döndürür.
    pub fn compile(&self) -> Result<PagedDocument, Vec<(String, Option<Range<usize>>)>> {
        let result = typst::compile::<PagedDocument>(self);
        result.output.map_err(|errors| {
            errors.iter().map(|d: &SourceDiagnostic| (d.message.to_string(), self.main_range(d))).collect()
        })
    }

    fn main_range(&self, d: &SourceDiagnostic) -> Option<Range<usize>> {
        // Hata başka bir dosyadaysa (ör. eval içinde) iz kaydında ana kaynağa ait ilk konumu ara.
        let spans = std::iter::once(d.span).chain(d.trace.iter().map(|t| DiagSpan::from(t.span)));
        for span in spans {
            if span.id() == Some(self.main) {
                if let Some(r) = self.range(span) {
                    return Some(r);
                }
            }
        }
        None
    }
}

fn project_path(name: &str) -> RootedPath {
    RootedPath::new(VirtualRoot::Project, VirtualPath::new(name).expect("geçerli yol"))
}

fn part_name(n: usize) -> String {
    format!("parca-{n}.typ")
}

/// Belgenin `n`. parçasını ayrıştırır; iş parçacıklarında aynı anda çağrılabilir.
pub fn part_source(n: usize, text: String) -> Source {
    let source = Source::new(FileId::new(project_path(&part_name(n))), text);
    // Typst kaynağın özetini birazdan isteyecek; burada, paralelken hesaplanıp saklanır.
    typst::utils::hash128(&source);
    source
}

fn not_found(id: FileId) -> FileError {
    FileError::NotFound(id.vpath().get_with_slash().into())
}

pub fn to_pdf(doc: &PagedDocument) -> Result<Vec<u8>, String> {
    let options = typst_pdf::PdfOptions { tagged: false, ..Default::default() };
    typst_pdf::pdf(doc, &options)
        .map_err(|e| e.iter().map(|d| d.message.to_string()).collect::<Vec<_>>().join("; "))
}

impl World for DocWorld {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        fonts().book()
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            return Ok(self.source.clone());
        }
        if let Some(part) = self.parts.get(&id) {
            return Ok(part.clone());
        }
        let path = id.vpath().get_without_slash().to_string();
        if let VirtualRoot::Package(spec) = id.root() {
            return package_file(spec, &path)
                .map(|text| Source::new(id, text.into()))
                .ok_or_else(|| not_found(id));
        }
        let bytes = self.file(id)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| FileError::InvalidUtf8)?;
        Ok(Source::new(id, text.into()))
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main {
            return Ok(Bytes::from_string(self.source.clone()));
        }
        if let VirtualRoot::Package(spec) = id.root() {
            let path = id.vpath().get_without_slash().to_string();
            return package_file(spec, &path)
                .map(|text| Bytes::new(text.as_bytes().to_vec()))
                .ok_or_else(|| not_found(id));
        }
        self.files.get(&id).cloned().ok_or_else(|| not_found(id))
    }

    fn font(&self, index: usize) -> Option<Font> {
        fonts().font(index)
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}
