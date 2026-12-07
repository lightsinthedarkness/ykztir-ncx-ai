pub mod docx;
pub mod pdf;
pub mod pptx;
pub mod script;
pub mod xlsx;

use image::{ImageFormat, ImageReader, Limits as ImageLimits};
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use sop_core::{sha256_bytes, ParsedDocument, SopIngestionError, SopIngestionErrorCode};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::Path;
use zip::ZipArchive;

#[derive(Debug, Clone)]
pub struct ResourceLimits {
    pub max_file_bytes: u64,
    pub max_zip_entries: usize,
    pub max_uncompressed_entry_bytes: u64,
    pub max_total_uncompressed_bytes: u64,
    pub max_xlsx_cells: usize,
    pub max_images_per_doc: usize,
    pub max_image_bytes: usize,
    pub max_total_image_bytes: usize,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 100 * 1024 * 1024,
            max_zip_entries: 3_000,
            max_uncompressed_entry_bytes: 64 * 1024 * 1024,
            max_total_uncompressed_bytes: 1024 * 1024 * 1024,
            max_xlsx_cells: 200_000,
            max_images_per_doc: 600,
            max_image_bytes: 20 * 1024 * 1024,
            max_total_image_bytes: 300 * 1024 * 1024,
        }
    }
}

pub(crate) fn open_checked_zip<'a>(
    bytes: &'a [u8],
    limits: &ResourceLimits,
) -> Result<ZipArchive<Cursor<&'a [u8]>>, SopIngestionError> {
    let archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| {
        SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            "failed to open OOXML ZIP archive",
        )
    })?;
    if archive.len() > limits.max_zip_entries {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            format!(
                "archive entry count {} exceeds limit {}",
                archive.len(),
                limits.max_zip_entries
            ),
        ));
    }
    Ok(archive)
}

pub(crate) fn read_zip_entry_bounded(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    limits: &ResourceLimits,
    total_read: &mut u64,
) -> Result<Option<Vec<u8>>, SopIngestionError> {
    let file = match archive.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::CorruptFile,
                format!("corrupt ZIP entry '{name}'"),
            ));
        }
    };

    let remaining_total = limits
        .max_total_uncompressed_bytes
        .saturating_sub(*total_read);
    let cap = limits.max_uncompressed_entry_bytes.min(remaining_total);

    let mut buf = Vec::new();
    let mut limited = file.take(cap.saturating_add(1));
    limited.read_to_end(&mut buf).map_err(|_| {
        SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            format!("failed to read ZIP entry '{name}'"),
        )
    })?;

    if (buf.len() as u64) > cap {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            "ZIP entry exceeds uncompressed byte budget",
        ));
    }

    *total_read = total_read.saturating_add(buf.len() as u64);
    Ok(Some(buf))
}

pub(crate) fn resolve_rel_path(base_dir: &str, target: &str) -> Option<String> {
    let clean_target = target.replace('\\', "/");
    if clean_target.contains(':') {
        return None;
    }
    let joined = if let Some(stripped) = clean_target.strip_prefix('/') {
        stripped.to_string()
    } else if base_dir.is_empty() {
        clean_target
    } else {
        format!("{base_dir}/{clean_target}")
    };

    let mut stack: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            seg => stack.push(seg),
        }
    }
    Some(stack.join("/"))
}

/// Parses an OOXML `.rels` XML file into `rId -> resolved_zip_path`,
/// strictly ignoring any `TargetMode="External"` relationship.
pub(crate) fn parse_rels(xml: &str, base_dir: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e))
                if local_name(e.name().as_ref()) == b"Relationship" =>
            {
                let mut id = None;
                let mut target = None;
                let mut external = false;

                for attr in e.attributes().flatten() {
                    let key = local_name(attr.key.as_ref());
                    if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
                        if key == b"Id" {
                            id = Some(val.into_owned());
                        } else if key == b"Target" {
                            target = Some(val.into_owned());
                        } else if key == b"TargetMode" && val.eq_ignore_ascii_case("External") {
                            external = true;
                        }
                    }
                }

                if !external {
                    if let (Some(rid), Some(tgt)) = (id, target) {
                        if let Some(resolved) = resolve_rel_path(base_dir, &tgt) {
                            map.insert(rid, resolved);
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    map
}

pub(crate) fn local_name(raw: &[u8]) -> &[u8] {
    match raw.iter().rposition(|&b| b == b':') {
        Some(idx) => &raw[idx + 1..],
        None => raw,
    }
}

/// Resolves an XML general/character entity reference (`&amp;`, `&lt;`, `&#x20;`, etc.)
/// emitted as `Event::GeneralRef` by `quick-xml >= 0.38`.
pub(crate) fn resolve_general_ref(e: &quick_xml::events::BytesRef<'_>) -> Option<String> {
    if let Ok(Some(ch)) = e.resolve_char_ref() {
        return Some(ch.to_string());
    }
    if let Ok(name) = e.xml_content(XmlVersion::Implicit1_0) {
        if let Some(resolved) = quick_xml::escape::resolve_xml_entity(&name) {
            return Some(resolved.to_string());
        }
    }
    None
}

/// Normalize extracted image bytes to PNG or JPEG.
/// Returns `(bytes, ext, mime_type)`, or `None` for unsupported formats (e.g. `.emf`/`.wmf`).
pub(crate) fn normalize_image_bytes(
    raw: &[u8],
    filename_hint: &str,
) -> Option<(Vec<u8>, String, String)> {
    let lower = filename_hint.to_ascii_lowercase();
    if lower.ends_with(".emf") || lower.ends_with(".wmf") {
        return None;
    }
    // Always validate dimensions & decode within strict bounds (blocking pixel-flood PNG/JPEG
    // polyglots) instead of trusting raw magic bytes alone.
    let mut reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .ok()?;
    let mut img_limits = ImageLimits::default();
    img_limits.max_image_width = Some(16_384);
    img_limits.max_image_height = Some(16_384);
    img_limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(img_limits);
    let format = reader.format();
    let decoded = reader.decode().ok()?;
    if format == Some(ImageFormat::Png)
        && raw.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
    {
        return Some((raw.to_vec(), "png".to_string(), "image/png".to_string()));
    }
    if format == Some(ImageFormat::Jpeg) && raw.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some((raw.to_vec(), "jpg".to_string(), "image/jpeg".to_string()));
    }
    let mut out = Cursor::new(Vec::new());
    decoded.write_to(&mut out, ImageFormat::Png).ok()?;
    Some((out.into_inner(), "png".to_string(), "image/png".to_string()))
}

pub(crate) fn check_image_budget(
    img_count: usize,
    img_len: usize,
    total_img_bytes: &mut usize,
    limits: &ResourceLimits,
) -> Result<(), SopIngestionError> {
    if img_count >= limits.max_images_per_doc {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            format!("image count exceeds limit {}", limits.max_images_per_doc),
        ));
    }
    if img_len > limits.max_image_bytes {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            format!(
                "single image size {img_len} exceeds limit {}",
                limits.max_image_bytes
            ),
        ));
    }
    let next_total = total_img_bytes.saturating_add(img_len);
    if next_total > limits.max_total_image_bytes {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            format!(
                "total image bytes {next_total} exceeds limit {}",
                limits.max_total_image_bytes
            ),
        ));
    }
    *total_img_bytes = next_total;
    Ok(())
}

pub fn parse_document(
    path: &Path,
    limits: &ResourceLimits,
) -> Result<ParsedDocument, SopIngestionError> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::FileNotFound,
                "source file does not exist",
            ));
        }
        Err(e) => {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::InvalidPath,
                format!("cannot inspect source file: {e}"),
            ));
        }
    };

    if meta.len() == 0 {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::EmptyFile,
            "source file is empty (0 bytes)",
        ));
    }
    if meta.len() > limits.max_file_bytes {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            format!(
                "source file size {} exceeds limit {}",
                meta.len(),
                limits.max_file_bytes
            ),
        ));
    }

    let source_filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            SopIngestionError::new(
                SopIngestionErrorCode::InvalidPath,
                "source path missing valid UTF-8 filename",
            )
        })?
        .to_string();

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let bytes = std::fs::read(path).map_err(|e| {
        SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            format!("failed to read source file: {e}"),
        )
    })?;
    let sha = sha256_bytes(&bytes);

    match ext.as_str() {
        "docx" => docx::parse_docx(&bytes, &source_filename, &sha, limits),
        "pdf" => pdf::parse_pdf(&bytes, &source_filename, &sha, limits),
        "pptx" => pptx::parse_pptx(&bytes, &source_filename, &sha, limits),
        "xlsx" => xlsx::parse_xlsx(&bytes, &source_filename, &sha, limits),
        "md" | "yaml" | "yml" | "sh" | "sql" | "xml" => {
            script::parse_script_or_markdown(&bytes, &ext, &source_filename, &sha)
        }
        _ => Err(SopIngestionError::new(
            SopIngestionErrorCode::UnsupportedFormat,
            format!("unsupported format '.{ext}'"),
        )),
    }
}
