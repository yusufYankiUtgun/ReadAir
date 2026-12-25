//! Markdown, DOCX ve PPTX belgelerini Typst ile dizip bellekte PDF üretir.

pub mod docx;
pub mod markdown;
pub mod pptx;
mod fonts;
mod mathfix;
mod md_math;
mod typst_text;
pub mod world;

/// Dönüştürme sonucu: bellekte PDF ve kullanıcıya gösterilebilecek uyarılar.
pub struct Converted {
    pub pdf: Vec<u8>,
    pub warnings: Vec<String>,
}

pub use world::warm_up;
