use crate::parser::{check_image_budget, normalize_image_bytes, ResourceLimits};
use flate2::read::ZlibDecoder;
use image::{DynamicImage, GrayImage, ImageFormat, RgbImage};
use lopdf::{Document, Object, Stream};
use sop_core::{
    BlockType, ParsedBlock, ParsedDocument, ParsedImage, SopIngestionError, SopIngestionErrorCode,
};
use std::collections::HashSet;
use std::io::{Cursor, Read};

fn is_only_dct_filter(stream: &Stream) -> bool {
    match stream.dict.get(b"Filter") {
        Ok(Object::Name(n)) => n == b"DCTDecode",
        Ok(Object::Array(arr)) => {
            arr.len() == 1 && matches!(arr.first(), Some(Object::Name(n)) if n == b"DCTDecode")
        }
        _ => false,
    }
}

fn is_only_flate_filter(stream: &Stream) -> bool {
    match stream.dict.get(b"Filter") {
        Ok(Object::Name(n)) => n == b"FlateDecode",
        Ok(Object::Array(arr)) => {
            arr.len() == 1 && matches!(arr.first(), Some(Object::Name(n)) if n == b"FlateDecode")
        }
        _ => false,
    }
}

fn color_space_name(doc: &Document, stream: &Stream) -> String {
    match stream.dict.get(b"ColorSpace") {
        Ok(Object::Name(n)) => String::from_utf8_lossy(n).to_string(),
        Ok(Object::Reference(r)) => match doc.get_object(*r) {
            Ok(Object::Name(n)) => String::from_utf8_lossy(n).to_string(),
            Ok(Object::Array(arr)) => arr
                .first()
                .and_then(|o| o.as_name().ok())
                .map(|n| String::from_utf8_lossy(n).to_string())
                .unwrap_or_default(),
            _ => String::new(),
        },
        Ok(Object::Array(arr)) => arr
            .first()
            .and_then(|o| o.as_name().ok())
            .map(|n| String::from_utf8_lossy(n).to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn decompress_stream_bounded(stream: &Stream, cap: u64) -> Result<Vec<u8>, SopIngestionError> {
    if is_only_flate_filter(stream) {
        let mut decoder = ZlibDecoder::new(stream.content.as_slice()).take(cap.saturating_add(1));
        let mut out = Vec::new();
        if decoder.read_to_end(&mut out).is_err() {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::CorruptFile,
                "PDF FlateDecode stream is corrupt or unreadable",
            ));
        }
        if (out.len() as u64) > cap {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::ResourceLimitExceeded,
                "PDF FlateDecode stream exceeds uncompressed byte limit",
            ));
        }
        return Ok(out);
    }

    // Fail closed on chained or unsupported decompression filters (e.g. [/FlateDecode /FlateDecode])
    // instead of calling unbounded `stream.decompressed_content()`.
    if stream.dict.get(b"Filter").is_ok() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            "unsupported or chained PDF image decompression filter rejected",
        ));
    }

    if (stream.content.len() as u64) > cap {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            "PDF image stream exceeds max_uncompressed_entry_bytes",
        ));
    }
    Ok(stream.content.clone())
}

fn encode_raw_pdf_image_to_png(
    doc: &Document,
    stream: &Stream,
    limits: &ResourceLimits,
    total_uncompressed: &mut u64,
) -> Result<Option<(Vec<u8>, String, String)>, SopIngestionError> {
    if is_only_dct_filter(stream) {
        return Ok(normalize_image_bytes(&stream.content, "xobj.jpg"));
    }

    let width = stream
        .dict
        .get(b"Width")
        .and_then(Object::as_i64)
        .unwrap_or(0);
    let height = stream
        .dict
        .get(b"Height")
        .and_then(Object::as_i64)
        .unwrap_or(0);
    if width <= 0 || height <= 0 || width > 16_384 || height > 16_384 {
        return Ok(None);
    }
    let bpc = stream
        .dict
        .get(b"BitsPerComponent")
        .and_then(Object::as_i64)
        .unwrap_or(8);
    if bpc != 8 {
        return Ok(None);
    }

    let cs = color_space_name(doc, stream);
    let channels: u64 = match cs.as_str() {
        "DeviceGray" => 1,
        "DeviceCMYK" => 4,
        _ => 3,
    };
    let expected_bytes = (width as u64)
        .saturating_mul(height as u64)
        .saturating_mul(channels);
    let remaining = limits
        .max_total_uncompressed_bytes
        .saturating_sub(*total_uncompressed);
    let cap = limits.max_uncompressed_entry_bytes.min(remaining);
    if expected_bytes > cap {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            "PDF image dimensions exceed uncompressed byte budget",
        ));
    }

    let pixels = decompress_stream_bounded(stream, cap)?;
    *total_uncompressed = total_uncompressed.saturating_add(pixels.len() as u64);

    let w = width as u32;
    let h = height as u32;

    let dyn_img: Option<DynamicImage> =
        if cs == "DeviceGray" || pixels.len() == (w as usize).saturating_mul(h as usize) {
            GrayImage::from_raw(w, h, pixels).map(DynamicImage::ImageLuma8)
        } else if cs == "DeviceRGB"
            || cs.is_empty()
            || pixels.len() == (w as usize).saturating_mul(h as usize).saturating_mul(3)
        {
            RgbImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgb8)
        } else if cs == "DeviceCMYK"
            && pixels.len() == (w as usize).saturating_mul(h as usize).saturating_mul(4)
        {
            let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
            for chunk in pixels.as_chunks::<4>().0 {
                let c = f32::from(chunk[0]) / 255.0;
                let m = f32::from(chunk[1]) / 255.0;
                let y = f32::from(chunk[2]) / 255.0;
                let k = f32::from(chunk[3]) / 255.0;
                rgb.push(((1.0 - c) * (1.0 - k) * 255.0).round() as u8);
                rgb.push(((1.0 - m) * (1.0 - k) * 255.0).round() as u8);
                rgb.push(((1.0 - y) * (1.0 - k) * 255.0).round() as u8);
            }
            RgbImage::from_raw(w, h, rgb).map(DynamicImage::ImageRgb8)
        } else {
            None
        };

    let Some(img) = dyn_img else {
        return Ok(None);
    };

    let mut out = Cursor::new(Vec::new());
    if img.write_to(&mut out, ImageFormat::Png).is_err() {
        return Ok(None);
    }
    Ok(Some((
        out.into_inner(),
        "png".to_string(),
        "image/png".to_string(),
    )))
}

pub const MAX_PDF_PAGES: usize = 500;

pub fn parse_pdf(
    bytes: &[u8],
    source_filename: &str,
    source_file_sha256: &str,
    limits: &ResourceLimits,
) -> Result<ParsedDocument, SopIngestionError> {
    // 1. Validate PDF structure, encryption, and page cap via lopdf BEFORE running pdf-extract.
    let doc = Document::load_mem(bytes).map_err(|_| {
        SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            "failed to parse PDF structure",
        )
    })?;

    if doc.is_encrypted() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            "encrypted PDF is not readable without credentials",
        ));
    }

    let pages = doc.get_pages();
    if pages.len() > MAX_PDF_PAGES {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            format!(
                "PDF page count {} exceeds limit {MAX_PDF_PAGES}",
                pages.len()
            ),
        ));
    }

    // 2. Extract born-digital text blocks once structure/encryption/page bounds are verified.
    let mut blocks = Vec::new();
    if let Ok(raw_text) = pdf_extract::extract_text_from_mem(bytes) {
        for (page_idx, page_text) in raw_text.split('\x0c').enumerate() {
            let page_label = format!("Page {}", page_idx + 1);
            let section_path = vec![page_label.clone()];
            for para in page_text.split("\n\n") {
                let cleaned = para.trim();
                if cleaned.is_empty() {
                    continue;
                }
                let block_index = blocks.len();
                blocks.push(ParsedBlock {
                    block_index,
                    block_type: BlockType::Paragraph,
                    section_path: section_path.clone(),
                    section_heading: page_label.clone(),
                    text: cleaned.to_string(),
                });
            }
        }
    }

    let mut images = Vec::new();
    let mut total_img_bytes = 0usize;
    let mut total_uncompressed = 0u64;
    let mut seen_objects = HashSet::new();

    for (page_num, page_id) in pages {
        let page_label = format!("Page {page_num}");
        let section_path = vec![page_label.clone()];
        let anchor_block = blocks
            .iter()
            .rposition(|b| b.section_heading == page_label)
            .unwrap_or_else(|| blocks.len().saturating_sub(1));

        let Ok(page_dict) = doc.get_dictionary(page_id) else {
            continue;
        };
        let Ok(resources_obj) = page_dict.get(b"Resources") else {
            continue;
        };
        let Ok(resources_dict) = doc
            .dereference(resources_obj)
            .and_then(|(_, o)| o.as_dict())
        else {
            continue;
        };
        let Ok(xobj_entry) = resources_dict.get(b"XObject") else {
            continue;
        };
        let Ok(xobj_dict) = doc.dereference(xobj_entry).and_then(|(_, o)| o.as_dict()) else {
            continue;
        };

        for (_, obj_ref) in xobj_dict.iter() {
            let Ok(oid) = obj_ref.as_reference() else {
                continue;
            };
            if !seen_objects.insert(oid) {
                continue;
            }
            let Ok(Object::Stream(stream)) = doc.get_object(oid) else {
                continue;
            };
            let is_image = stream
                .dict
                .get(b"Subtype")
                .and_then(Object::as_name)
                .map(|n| n == b"Image")
                .unwrap_or(false);
            if !is_image {
                continue;
            }

            if let Some((norm_bytes, ext, mime)) =
                encode_raw_pdf_image_to_png(&doc, stream, limits, &mut total_uncompressed)?
            {
                check_image_budget(images.len(), norm_bytes.len(), &mut total_img_bytes, limits)?;
                let order_index = images.len();
                images.push(ParsedImage {
                    order_index,
                    block_index: anchor_block,
                    section_path: section_path.clone(),
                    section_heading: page_label.clone(),
                    filename: format!("img{order_index}.{ext}"),
                    mime_type: mime,
                    data: norm_bytes,
                });
            }
        }
    }

    if blocks.is_empty() && images.is_empty() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::EmptyFile,
            "PDF contains neither extractable text nor images",
        ));
    }

    Ok(ParsedDocument {
        source_filename: source_filename.to_string(),
        source_file_sha256: source_file_sha256.to_string(),
        blocks,
        images,
    })
}

#[cfg(test)]
mod pdf_filter_tests {
    use super::*;
    use lopdf::Dictionary;

    #[test]
    fn decompress_stream_rejects_chained_and_unsupported_filters() {
        let mut chained_dict = Dictionary::new();
        chained_dict.set(
            "Filter",
            Object::Array(vec![
                Object::Name(b"FlateDecode".to_vec()),
                Object::Name(b"FlateDecode".to_vec()),
            ]),
        );
        let chained = Stream::new(
            chained_dict,
            vec![0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
        );
        let err = decompress_stream_bounded(&chained, 1024).expect_err("chained filter must fail");
        assert_eq!(err.code, SopIngestionErrorCode::ResourceLimitExceeded);

        let mut lzw_dict = Dictionary::new();
        lzw_dict.set("Filter", Object::Name(b"LZWDecode".to_vec()));
        let lzw = Stream::new(lzw_dict, vec![0x80, 0x01]);
        let err = decompress_stream_bounded(&lzw, 1024).expect_err("unsupported filter must fail");
        assert_eq!(err.code, SopIngestionErrorCode::ResourceLimitExceeded);
    }

    #[test]
    fn normalize_image_bytes_rejects_corrupt_png_and_jpeg_payloads() {
        let bad_png = b"\x89PNG\r\n\x1a\nnot-a-valid-png";
        assert!(normalize_image_bytes(bad_png, "bad.png").is_none());
        let bad_jpg = b"\xff\xd8\xff\xe0not-a-valid-jpeg";
        assert!(normalize_image_bytes(bad_jpg, "bad.jpg").is_none());
    }
}
