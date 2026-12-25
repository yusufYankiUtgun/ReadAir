//! Temalı PDF dışa aktarımı: MuPDF'in vektör renk filtresi (`pdf_new_color_filter`) ile
//! ReadAir renk matrisini doğrudan PDF içerik akışına, gölgelendirmelere ve görsellere uygular.
//!
//! Orijinal temada belge dokunulmadan vektör PDF olarak kaydedilir. Temalı dışa aktarımda ise
//! yazılar, vektör çizimler, bağlantılar, içindekiler ve metin seçimi/arama korunur; sayfa
//! zeminine tema arka planı yerleştirilir ve renkler aynı Q12 / kayan nokta matrisiyle dönüşür.

use std::cell::Cell;
use std::ffi::{c_int, c_void, CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use mupdf::pdf::{Encryption, PdfDocument, PdfWriteOptions};
use mupdf::Document;
use mupdf_sys::*;

use crate::doc::{self, Source};
use crate::themes::{self, ThemeTransform};

/// Dışa aktarımda kullanılacak tema ayarları.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportTheme {
    pub id: String,
    pub bg: String,
    pub fg: String,
    pub vibrance: f32,
    pub preserve_images: bool,
}

impl ExportTheme {
    pub fn from_settings(s: &crate::settings::Settings) -> Self {
        let theme = themes::find(&s.str("page_theme"), &s.str("custom_bg"), &s.str("custom_fg"));
        Self {
            id: theme.id.to_string(),
            bg: theme.bg,
            fg: theme.fg,
            vibrance: s.f64("vibrance") as f32,
            preserve_images: s.bool("preserve_images"),
        }
    }

    pub fn is_original(&self) -> bool {
        self.id == themes::ORIGINAL
    }

    pub fn label(&self) -> &'static str {
        if self.id == themes::CUSTOM {
            return "Özel";
        }
        themes::PRESETS.iter().find(|p| p.0 == self.id).map(|p| p.1).unwrap_or("Özel")
    }

    /// Önerilen dosya adı eki (`None` → Orijinal temada ek koyma).
    pub fn filename_slug(&self) -> Option<&'static str> {
        match self.id.as_str() {
            themes::ORIGINAL => None,
            "sepia" => Some("sepya"),
            "paper" => Some("kagit"),
            "dark-sepia" => Some("koyu-sepya"),
            "dark-gray" => Some("koyu-gri"),
            "charcoal" => Some("komur"),
            "nord" => Some("gece-mavisi"),
            "solarized" => Some("solarized"),
            "oled" => Some("oled-siyah"),
            themes::CUSTOM => Some("ozel"),
            _ => Some("temali"),
        }
    }

    pub fn transform(&self) -> Option<ThemeTransform> {
        if self.is_original() {
            return None;
        }
        let (a, off) = themes::color_matrix(&self.bg, &self.fg, self.vibrance);
        Some(ThemeTransform::from_matrix(&a, off))
    }
}

/// Önerilen PDF dosya adını üretir (örn. `rapor-gece-mavisi.pdf` veya `rapor.pdf`).
pub fn suggested_filename(doc_path: Option<&str>, theme: &ExportTheme) -> String {
    let stem = doc_path
        .and_then(|p| Path::new(p).file_stem())
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("belge");
    match theme.filename_slug() {
        Some(slug) => format!("{stem}-{slug}.pdf"),
        None => format!("{stem}.pdf"),
    }
}

/// Belgeyi (isteğe bağlı sayfa alt kümesi ve tema ile) PDF olarak kaydeder.
pub fn export_pdf(
    source: &Source,
    password: Option<&str>,
    out: &Path,
    pages: Option<&[usize]>,
    theme: Option<&ExportTheme>,
) -> Result<(), String> {
    let Some(theme) = theme.filter(|t| !t.is_original()) else {
        return doc::export_pdf(source, password, out, pages);
    };
    let pdf_bytes = source_to_pdf_bytes(source, password, pages)?;
    let res = recolor_and_save(&pdf_bytes, out, theme);
    doc::empty_store();
    unsafe {
        libc::malloc_trim(0);
    }
    res
}

/// Herhangi bir ReadAir kaynağını (PDF, DOCX/MD bellekte PDF, EPUB/XPS…) şifresiz PDF baytlarına çevirir.
fn source_to_pdf_bytes(source: &Source, password: Option<&str>, pages: Option<&[usize]>) -> Result<Vec<u8>, String> {
    let err = |e: mupdf::Error| e.to_string();
    if pages.is_none() {
        if let Source::Bytes(b) = source {
            return Ok(b.as_ref().clone());
        }
    }
    let mut pdf = match source {
        Source::Bytes(b) => PdfDocument::from_bytes(b).map_err(err)?,
        Source::File(path) => {
            let mut doc = Document::open(path.to_string_lossy().as_ref()).map_err(err)?;
            let needs_pw = doc.needs_password().unwrap_or(false);
            if needs_pw {
                doc.authenticate(password.unwrap_or("")).map_err(err)?;
            }
            if doc.is_pdf() {
                if !needs_pw && pages.is_none() {
                    return std::fs::read(path).map_err(|e| e.to_string());
                }
                PdfDocument::try_from(doc).map_err(err)?
            } else {
                if doc.is_reflowable().unwrap_or(false) {
                    let _ = doc.layout(480.0, 680.0, 12.0);
                }
                doc.convert_to_pdf(0, -1, 0).map_err(err)?
            }
        }
    };
    if let Some(p) = pages {
        pdf.select_pages(p.to_vec()).map_err(err)?;
    }
    let mut opts = PdfWriteOptions::default();
    opts.set_encryption(Encryption::None);
    let mut buf = Vec::new();
    pdf.write_to_with_options(&mut buf, opts).map_err(err)?;
    Ok(buf)
}

#[inline]
fn pdf_name(enum_val: u32) -> *mut pdf_obj {
    enum_val as usize as *mut pdf_obj
}

unsafe fn take_err(err: *mut mupdf_error_t) -> Result<(), String> {
    if err.is_null() {
        return Ok(());
    }
    let msg = if (*err).message.is_null() {
        format!("MuPDF hatası ({})", (*err).type_)
    } else {
        CStr::from_ptr((*err).message).to_string_lossy().into_owned()
    };
    mupdf_drop_error(err);
    Err(msg)
}

struct RecolorState {
    rgb_cs: *mut fz_colorspace,
    matrix: [[f32; 3]; 3],
    offset: [f32; 3],
    tf: ThemeTransform,
    preserve_images: bool,
    page_box: Cell<[f32; 4]>,
    page_area: Cell<f32>,
}

unsafe extern "C" fn color_rewrite(
    ctx: *mut fz_context,
    opaque: *mut c_void,
    cs_obj: *mut *mut pdf_obj,
    n: *mut c_int,
    color: *mut f32,
) {
    if opaque.is_null() || cs_obj.is_null() || n.is_null() || color.is_null() {
        return;
    }
    let obj = *cs_obj;
    if obj.is_null() {
        return;
    }
    let pattern = pdf_name(PDF_ENUM_NAME_Pattern);
    if pdf_name_eq(ctx, obj, pattern) != 0 {
        return;
    }
    if pdf_is_array(ctx, obj) != 0 && pdf_name_eq(ctx, pdf_array_get(ctx, obj, 0), pattern) != 0 {
        return;
    }
    let ty = pdf_dict_get(ctx, obj, pdf_name(PDF_ENUM_NAME_Type));
    if !ty.is_null() && pdf_name_eq(ctx, ty, pattern) != 0 {
        return;
    }

    let state = &*(opaque as *const RecolorState);
    let mut out = [0.0f32; 4];
    if *n != 0 {
        let cs = pdf_load_colorspace(ctx, obj);
        if !cs.is_null() {
            fz_convert_color(
                ctx,
                cs,
                color,
                state.rgb_cs,
                out.as_mut_ptr(),
                ptr::null_mut(),
                fz_default_color_params,
            );
            fz_drop_colorspace(ctx, cs);
        }
        let mapped = themes::apply(&state.matrix, state.offset, [out[0], out[1], out[2]]);
        out[0] = mapped[0];
        out[1] = mapped[1];
        out[2] = mapped[2];
        *n = 3;
    }
    pdf_drop_obj(ctx, obj);
    *cs_obj = pdf_name(PDF_ENUM_NAME_DeviceRGB);
    ptr::copy_nonoverlapping(out.as_ptr(), color, 4);
}

unsafe extern "C" fn vertex_rewrite(
    ctx: *mut fz_context,
    opaque: *mut c_void,
    _dst_cs: *mut fz_colorspace,
    d: *mut f32,
    src_cs: *mut fz_colorspace,
    s: *const f32,
) {
    if opaque.is_null() || d.is_null() || src_cs.is_null() || s.is_null() {
        return;
    }
    let state = &*(opaque as *const RecolorState);
    let mut rgb = [0.0f32; 4];
    fz_convert_color(
        ctx,
        src_cs,
        s,
        state.rgb_cs,
        rgb.as_mut_ptr(),
        ptr::null_mut(),
        fz_default_color_params,
    );
    let mapped = themes::apply(&state.matrix, state.offset, [rgb[0], rgb[1], rgb[2]]);
    *d.add(0) = mapped[0];
    *d.add(1) = mapped[1];
    *d.add(2) = mapped[2];
}

unsafe extern "C" fn shade_rewrite(
    _ctx: *mut fz_context,
    opaque: *mut c_void,
    _src_cs: *mut fz_colorspace,
    dst_cs: *mut *mut fz_colorspace,
) -> Option<
    unsafe extern "C" fn(
        *mut fz_context,
        *mut c_void,
        *mut fz_colorspace,
        *mut f32,
        *mut fz_colorspace,
        *const f32,
    ),
> {
    if opaque.is_null() || dst_cs.is_null() {
        return None;
    }
    let state = &*(opaque as *const RecolorState);
    *dst_cs = state.rgb_cs;
    Some(vertex_rewrite)
}

/// Birim karenin (`[0,0]..[1,1]`) `ctm` ile sayfa uzayındaki kapladığı alan:
/// görüntüleyicideki (`doc::page_info`) aynı eşikle fotoğrafları korur, tam sayfa taramaları temalar.
fn should_preserve_image(ctm: fz_matrix, page_box: [f32; 4], page_area: f32) -> bool {
    let corners = [(0.0f32, 0.0f32), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    for (u, v) in corners {
        let x = u * ctm.a + v * ctm.c + ctm.e;
        let y = u * ctm.b + v * ctm.d + ctm.f;
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let w = (x1.min(page_box[2]) - x0.max(page_box[0])).max(0.0);
    let h = (y1.min(page_box[3]) - y0.max(page_box[1])).max(0.0);
    w >= 8.0 && h >= 8.0 && w * h <= 0.5 * page_area
}

/// Premultiplied RGBA tamponunda alfa kanalını koruyarak RGB kanallarına tema uygular.
fn apply_rgba_premul(tf: &ThemeTransform, data: &mut [u8], stride: usize, width: usize, height: usize) {
    let mut px3 = [0u8; 3];
    for y in 0..height {
        let row = &mut data[y * stride..y * stride + width * 4];
        for p in row.chunks_exact_mut(4) {
            let a = p[3] as u32;
            if a == 0 {
                continue;
            }
            if a == 255 {
                px3 = [p[0], p[1], p[2]];
                tf.apply_rgb(&mut px3, 3, 1, 1, &[]);
                p[0] = px3[0];
                p[1] = px3[1];
                p[2] = px3[2];
            } else {
                let half = a / 2;
                px3[0] = ((p[0] as u32 * 255 + half) / a).min(255) as u8;
                px3[1] = ((p[1] as u32 * 255 + half) / a).min(255) as u8;
                px3[2] = ((p[2] as u32 * 255 + half) / a).min(255) as u8;
                tf.apply_rgb(&mut px3, 3, 1, 1, &[]);
                p[0] = ((px3[0] as u32 * a + 127) / 255) as u8;
                p[1] = ((px3[1] as u32 * a + 127) / 255) as u8;
                p[2] = ((px3[2] as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

unsafe extern "C" fn image_rewrite(
    ctx: *mut fz_context,
    opaque: *mut c_void,
    image: *mut *mut fz_image,
    ctm: fz_matrix,
    _im_obj: *mut pdf_obj,
) {
    if opaque.is_null() || image.is_null() {
        return;
    }
    let orig = *image;
    if orig.is_null() || (*orig).imagemask() != 0 {
        return;
    }
    let state = &*(opaque as *const RecolorState);
    if state.preserve_images && should_preserve_image(ctm, state.page_box.get(), state.page_area.get()) {
        return;
    }
    let mut pix = fz_get_unscaled_pixmap_from_image(ctx, orig);
    if pix.is_null() {
        return;
    }
    if (*pix).colorspace != state.rgb_cs {
        let pix2 = fz_convert_pixmap(
            ctx,
            pix,
            state.rgb_cs,
            ptr::null_mut(),
            ptr::null_mut(),
            fz_default_color_params,
            1,
        );
        fz_drop_pixmap(ctx, pix);
        pix = pix2;
        if pix.is_null() {
            return;
        }
    }
    let w = (*pix).w.max(0) as usize;
    let h = (*pix).h.max(0) as usize;
    let stride = (*pix).stride as usize;
    let n = (*pix).n as usize;
    let alpha = (*pix).alpha != 0;
    if w > 0 && h > 0 && !(*pix).samples.is_null() && stride >= w * n {
        let buf = std::slice::from_raw_parts_mut((*pix).samples, stride * h);
        if !alpha && n == 3 {
            state.tf.apply_rgb(buf, stride, w, h, &[]);
        } else if alpha && n == 4 {
            apply_rgba_premul(&state.tf, buf, stride, w, h);
        }
    }
    let new_img = fz_new_image_from_pixmap(ctx, pix, (*orig).mask);
    fz_drop_pixmap(ctx, pix);
    if !new_img.is_null() {
        fz_drop_image(ctx, orig);
        *image = new_img;
    }
}

unsafe fn page_media_box(ctx: *mut fz_context, page: *mut pdf_page) -> [f32; 4] {
    let mb_obj = pdf_dict_get_inheritable(ctx, (*page).obj, pdf_name(PDF_ENUM_NAME_MediaBox));
    let r = if !mb_obj.is_null() {
        pdf_to_rect(ctx, mb_obj)
    } else {
        pdf_bound_page(ctx, page, FZ_MEDIA_BOX)
    };
    let x0 = r.x0.min(r.x1);
    let y0 = r.y0.min(r.y1);
    let x1 = r.x0.max(r.x1);
    let y1 = r.y0.max(r.y1);
    if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
        [0.0, 0.0, 595.0, 842.0]
    } else {
        [x0, y0, x1, y1]
    }
}

/// Sayfanın önüne tema arka plan dikdörtgenini ve varsayılan yazı rengini ekler.
unsafe fn prepend_page_background(
    ctx: *mut fz_context,
    pdf: *mut pdf_document,
    page: *mut pdf_page,
    media_box: [f32; 4],
    bg: [f32; 3],
    fg: [f32; 3],
) -> Result<(), String> {
    let [x0, y0, x1, y1] = media_box;
    let ops = format!(
        "q\n{:.4} {:.4} {:.4} rg\n{:.3} {:.3} {:.3} {:.3} re f\nQ\n{:.4} {:.4} {:.4} rg\n{:.4} {:.4} {:.4} RG\n",
        bg[0],
        bg[1],
        bg[2],
        x0,
        y0,
        x1 - x0,
        y1 - y0,
        fg[0],
        fg[1],
        fg[2],
        fg[0],
        fg[1],
        fg[2],
    );
    let buf = fz_new_buffer_from_copied_data(ctx, ops.as_ptr(), ops.len());
    if buf.is_null() {
        return Err("arka plan tamponu oluşturulamadı".into());
    }
    let mut err = ptr::null_mut();
    let bg_stm = mupdf_pdf_add_stream(ctx, pdf, buf, ptr::null_mut(), 0, &mut err);
    fz_drop_buffer(ctx, buf);
    take_err(err)?;

    let existing = pdf_dict_get(ctx, (*page).obj, pdf_name(PDF_ENUM_NAME_Contents));
    if existing.is_null() {
        pdf_dict_put_drop(ctx, (*page).obj, pdf_name(PDF_ENUM_NAME_Contents), bg_stm);
        return Ok(());
    }
    let mut err = ptr::null_mut();
    let arr = mupdf_pdf_new_array(ctx, pdf, 2, &mut err);
    if let Err(e) = take_err(err) {
        pdf_drop_obj(ctx, bg_stm);
        return Err(e);
    }
    pdf_array_push_drop(ctx, arr, bg_stm);
    if pdf_is_array(ctx, existing) != 0 {
        let len = pdf_array_len(ctx, existing);
        for k in 0..len {
            let item = pdf_array_get(ctx, existing, k);
            if !item.is_null() {
                pdf_array_push(ctx, arr, item);
            }
        }
    } else {
        pdf_array_push(ctx, arr, existing);
    }
    pdf_dict_put_drop(ctx, (*page).obj, pdf_name(PDF_ENUM_NAME_Contents), arr);
    Ok(())
}

fn recolor_and_save(pdf_bytes: &[u8], out: &Path, theme: &ExportTheme) -> Result<(), String> {
    let (matrix, offset) = themes::color_matrix(&theme.bg, &theme.fg, theme.vibrance);
    let tf = ThemeTransform::from_matrix(&matrix, offset);
    let bg_rgb = themes::hex_to_rgb(&theme.bg);
    let fg_rgb = themes::hex_to_rgb(&theme.fg);

    // Geçici kardeş dosya: hata olursa hedef dosya yarıda kalmasın.
    let tmp_name = format!(
        ".{}.readair-{}.tmp",
        out.file_name().and_then(|n| n.to_str()).unwrap_or("export"),
        std::process::id()
    );
    let tmp_path = out.parent().map(|d| d.join(&tmp_name)).unwrap_or_else(|| Path::new(&tmp_name).to_path_buf());
    let c_tmp = CString::new(tmp_path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;

    let result = unsafe {
        let ctx = doc::raw_ctx();
        let buf = fz_new_buffer_from_copied_data(ctx, pdf_bytes.as_ptr(), pdf_bytes.len());
        if buf.is_null() {
            return Err("PDF tamponu oluşturulamadı".into());
        }
        let mut err = ptr::null_mut();
        let pdf = mupdf_pdf_open_document_from_bytes(ctx, buf, &mut err);
        fz_drop_buffer(ctx, buf);
        take_err(err)?;
        if pdf.is_null() {
            return Err("PDF açılamadı".into());
        }

        let work = (|| -> Result<(), String> {
            // CMYK OutputIntent varsa kaldır: DeviceRGB renkler bozulmasın.
            let trailer = pdf_trailer(ctx, pdf);
            let root = pdf_dict_get(ctx, trailer, pdf_name(PDF_ENUM_NAME_Root));
            if !root.is_null() {
                pdf_dict_del(ctx, root, pdf_name(PDF_ENUM_NAME_OutputIntents));
            }

            let mut err = ptr::null_mut();
            let count = mupdf_document_page_count(ctx, &mut (*pdf).super_, &mut err);
            take_err(err)?;

            let state = RecolorState {
                rgb_cs: fz_device_rgb(ctx),
                matrix,
                offset,
                tf,
                preserve_images: theme.preserve_images,
                page_box: Cell::new([0.0, 0.0, 595.0, 842.0]),
                page_area: Cell::new(595.0 * 842.0),
            };

            let mut copts: pdf_color_filter_options = std::mem::zeroed();
            copts.opaque = (&state as *const RecolorState as *mut RecolorState).cast();
            copts.color_rewrite = Some(color_rewrite);
            copts.image_rewrite = Some(image_rewrite);
            copts.shade_rewrite = Some(shade_rewrite);
            copts.repeated_image_rewrite = 0;

            let mut filter_list: [pdf_filter_factory; 2] = std::mem::zeroed();
            filter_list[0].filter = Some(pdf_new_color_filter);
            filter_list[0].options = (&mut copts as *mut pdf_color_filter_options).cast();

            let mut filter_opts: pdf_filter_options = std::mem::zeroed();
            filter_opts.recurse = 1;
            filter_opts.filters = filter_list.as_mut_ptr();

            for i in 0..count {
                let mut err = ptr::null_mut();
                let fz_p = mupdf_load_page(ctx, &mut (*pdf).super_, i, &mut err);
                take_err(err)?;
                if fz_p.is_null() {
                    continue;
                }
                let page = fz_p as *mut pdf_page;
                let mb = page_media_box(ctx, page);
                state.page_box.set(mb);
                state.page_area.set(((mb[2] - mb[0]) * (mb[3] - mb[1])).max(1.0));

                let page_res = (|| -> Result<(), String> {
                    let mut err = ptr::null_mut();
                    mupdf_pdf_filter_page_contents(ctx, page, &mut filter_opts, &mut err);
                    take_err(err)?;

                    let mut annot = pdf_first_annot(ctx, page);
                    while !annot.is_null() {
                        let mut err = ptr::null_mut();
                        mupdf_pdf_filter_annot_contents(ctx, annot, &mut filter_opts, &mut err);
                        take_err(err)?;
                        annot = pdf_next_annot(ctx, annot);
                    }

                    prepend_page_background(ctx, pdf, page, mb, bg_rgb, fg_rgb)
                })();

                fz_drop_page(ctx, fz_p);
                page_res?;
            }

            let mut pwo = pdf_default_write_options;
            pwo.do_compress = 1;
            pwo.do_compress_images = 1;
            pwo.do_compress_fonts = 1;
            pwo.do_garbage = 2;
            pwo.do_encrypt = PDF_ENCRYPT_NONE as c_int;

            let mut err = ptr::null_mut();
            mupdf_pdf_save_document(ctx, pdf, c_tmp.as_ptr(), pwo, &mut err);
            take_err(err)
        })();

        pdf_drop_document(ctx, pdf);
        work
    };

    match result {
        Ok(()) => std::fs::rename(&tmp_path, out).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_path);
            e.to_string()
        }),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp_path);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn sample_pdf_bytes() -> Vec<u8> {
        // Markdown dönüştürücüden gerçek bir çok-öğeli (başlık, paragraf, kod, link) vektör PDF üret.
        let md_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("README.md");
        readair_convert::markdown::convert(&md_path).expect("README.md → PDF").pdf
    }

    fn render_first_page(path: &Path) -> (u32, u32, Vec<u8>, String) {
        let doc = Document::open(path.to_string_lossy().as_ref()).expect("aç");
        let page = doc.load_page(0).expect("sayfa 0");
        let text = page.text(Default::default()).expect("metin");
        let b = page.bounds().expect("sınır");
        let content = doc::Content::load(&page).expect("liste");
        let w = 400i32;
        let scale = w as f32 / b.width().max(1.0);
        let h = ((b.height() * scale).min(600.0)).ceil() as i32;
        let region = doc::render_area(&content, b, scale, 0, mupdf::IRect { x0: 0, y0: 0, x1: w, y1: h }).expect("çiz");
        let tile = region.tile(region.all());
        (tile.width, tile.height, tile.data, text)
    }

    fn test_out_dir() -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-export");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn suggested_filenames() {
        let orig = ExportTheme {
            id: themes::ORIGINAL.into(),
            bg: "#FFFFFF".into(),
            fg: "#000000".into(),
            vibrance: 0.85,
            preserve_images: true,
        };
        assert_eq!(suggested_filename(Some("/tmp/rapor.docx"), &orig), "rapor.pdf");

        let nord = ExportTheme {
            id: "nord".into(),
            bg: "#2E3440".into(),
            fg: "#D8DEE9".into(),
            vibrance: 0.85,
            preserve_images: true,
        };
        assert_eq!(suggested_filename(Some("/tmp/ders-notu.pdf"), &nord), "ders-notu-gece-mavisi.pdf");
    }

    #[test]
    fn themed_vector_pdf_preserves_text_and_applies_colors() {
        let pdf = sample_pdf_bytes();
        let src = Source::Bytes(Arc::new(pdf));
        let out = test_out_dir().join("readair-test-nord.pdf");
        let theme = ExportTheme {
            id: "nord".into(),
            bg: "#2E3440".into(),
            fg: "#D8DEE9".into(),
            vibrance: 0.85,
            preserve_images: true,
        };
        export_pdf(&src, None, &out, None, Some(&theme)).expect("dışa aktar");

        let (w, _h, data, text) = render_first_page(&out);
        let _ = std::fs::remove_file(&out);

        // Vektör metin seçilebilir ve aranabilir kalmalı.
        assert!(text.contains("ReadAir"), "metin kayboldu: {}", &text[..text.len().min(200)]);

        // Köşe pikselinin arka plan rengi Gece Mavisi (#2E3440 = 46, 52, 64) olmalı.
        let bg = &data[0..3];
        assert!(
            (bg[0] as i32 - 46).abs() <= 2 && (bg[1] as i32 - 52).abs() <= 2 && (bg[2] as i32 - 64).abs() <= 2,
            "arka plan uyuşmadı: {bg:?}"
        );

        // Sayfada açık renkli yazı pikselleri (D8DEE9 = 216, 222, 233 civarı) bulunmalı.
        let has_light_text = data.chunks_exact(3).any(|p| p[0] > 170 && p[1] > 175 && p[2] > 185);
        assert!(has_light_text, "açık tema yazı pikseli bulunamadı (w={w})");
    }

    #[test]
    fn original_theme_exports_untouched() {
        let pdf = sample_pdf_bytes();
        let src = Source::Bytes(Arc::new(pdf));
        let out = test_out_dir().join("readair-test-orig.pdf");
        let theme = ExportTheme {
            id: themes::ORIGINAL.into(),
            bg: "#FFFFFF".into(),
            fg: "#000000".into(),
            vibrance: 0.85,
            preserve_images: true,
        };
        export_pdf(&src, None, &out, None, Some(&theme)).expect("dışa aktar");

        let (_w, _h, data, text) = render_first_page(&out);
        let _ = std::fs::remove_file(&out);
        assert!(text.contains("ReadAir"));
        assert_eq!(&data[0..3], &[255, 255, 255]);
    }

    #[test]
    fn preserve_images_toggles_embedded_photo_recoloring() {
        // 200x200 pt sayfada 60x60 pt (< %50 alan) saf beyaz-kırmızı desenli değil, düz kırmızı
        // bir görsel gömülü PDF oluştur.
        let mut pdf = PdfDocument::new();
        let page = pdf.new_page((200.0, 200.0)).expect("sayfa");
        let mut pix = mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_rgb(), 4, 4, false).expect("pix");
        for px in pix.samples_mut().chunks_exact_mut(3) {
            px[0] = 240;
            px[1] = 240;
            px[2] = 240;
        }
        let img = mupdf::Image::from_pixmap(&pix).expect("img");
        let im_obj = pdf.add_image(&img).expect("add_image");
        let mut xobj = pdf.new_dict().expect("xobj");
        xobj.dict_put("Im0", im_obj).expect("put Im0");
        let mut res = pdf.new_dict().expect("res");
        res.dict_put("XObject", xobj).expect("put XObject");
        let mut page_obj = pdf.find_page(0).expect("page 0");
        page_obj.dict_put("Resources", res).expect("put Resources");
        let content_bytes = b"q 60 0 0 60 70 70 cm /Im0 Do Q\n";
        let buf = mupdf::Buffer::from_bytes(content_bytes).expect("buf");
        let stm = pdf.add_stream(&buf, None, false).expect("stm");
        page_obj.dict_put("Contents", stm).expect("put Contents");
        drop(page);

        let mut raw = Vec::new();
        pdf.write_to(&mut raw).expect("write");
        let src = Source::Bytes(Arc::new(raw));

        // Resimleri koru AÇIK → 60x60 görsel (~240,240,240) açık kalır, köşe siyah (#000000) olur.
        let out_keep = test_out_dir().join("readair-test-img-keep.pdf");
        let mut theme = ExportTheme {
            id: "oled".into(),
            bg: "#000000".into(),
            fg: "#B8B8B8".into(),
            vibrance: 0.85,
            preserve_images: true,
        };
        export_pdf(&src, None, &out_keep, None, Some(&theme)).expect("keep");
        let (w, h, data, _) = render_first_page(&out_keep);
        let _ = std::fs::remove_file(&out_keep);
        let center = ((h / 2) * w + (w / 2)) as usize * 3;
        assert!(data[0] < 5 && data[1] < 5 && data[2] < 5, "köşe OLED siyah değil: {:?}", &data[0..3]);
        assert!(data[center] > 220, "korunan resim karardı: {:?}", &data[center..center + 3]);

        // Resimleri koru KAPALI → görsel OLED temasına dönüşür (beyaza yakın piksel koyulaşır).
        let out_tint = test_out_dir().join("readair-test-img-tint.pdf");
        theme.preserve_images = false;
        export_pdf(&src, None, &out_tint, None, Some(&theme)).expect("tint");
        let (w, h, data, _) = render_first_page(&out_tint);
        let _ = std::fs::remove_file(&out_tint);
        let center = ((h / 2) * w + (w / 2)) as usize * 3;
        assert!(data[center] < 30, "temalanan resim koyulaşmadı: {:?}", &data[center..center + 3]);
    }
}
