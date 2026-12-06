use crate::parser::{
    check_image_budget, local_name, normalize_image_bytes, open_checked_zip, parse_rels,
    read_zip_entry_bounded, resolve_general_ref, ResourceLimits,
};
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use sop_core::{
    BlockType, ParsedBlock, ParsedDocument, ParsedImage, SopIngestionError, SopIngestionErrorCode,
};
use std::path::Path;

fn parse_slide_rids(presentation_xml: &str) -> Vec<String> {
    let mut rids = Vec::new();
    let mut reader = Reader::from_str(presentation_xml);
    let mut buf = Vec::new();
    let mut in_sld_id_lst = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) if local_name(e.name().as_ref()) == b"sldIdLst" => {
                in_sld_id_lst = true;
            }
            Ok(Event::End(ref e)) if local_name(e.name().as_ref()) == b"sldIdLst" => {
                in_sld_id_lst = false;
            }
            Ok(Event::Empty(ref e)) | Ok(Event::Start(ref e))
                if in_sld_id_lst && local_name(e.name().as_ref()) == b"sldId" =>
            {
                for attr in e.attributes().flatten() {
                    if local_name(attr.key.as_ref()) == b"id" && attr.key.as_ref().contains(&b':') {
                        if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                            rids.push(v.into_owned());
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    rids
}

fn slide_rels_path(slide_zip_path: &str) -> (String, String) {
    let p = Path::new(slide_zip_path);
    let parent = p
        .parent()
        .and_then(|d| d.to_str())
        .unwrap_or("ppt/slides")
        .replace('\\', "/");
    let fname = p
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("slide1.xml");
    let rels = if parent.is_empty() {
        format!("_rels/{fname}.rels")
    } else {
        format!("{parent}/_rels/{fname}.rels")
    };
    (rels, parent)
}

pub fn parse_pptx(
    bytes: &[u8],
    source_filename: &str,
    source_file_sha256: &str,
    limits: &ResourceLimits,
) -> Result<ParsedDocument, SopIngestionError> {
    let mut archive = open_checked_zip(bytes, limits)?;
    let mut total_read = 0u64;

    let pres_bytes = read_zip_entry_bounded(
        &mut archive,
        "ppt/presentation.xml",
        limits,
        &mut total_read,
    )?
    .ok_or_else(|| {
        SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            "PPTX archive missing ppt/presentation.xml",
        )
    })?;
    let pres_xml = String::from_utf8(pres_bytes).map_err(|_| {
        SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            "ppt/presentation.xml is not valid UTF-8",
        )
    })?;

    let pres_rels = if let Some(r_bytes) = read_zip_entry_bounded(
        &mut archive,
        "ppt/_rels/presentation.xml.rels",
        limits,
        &mut total_read,
    )? {
        String::from_utf8(r_bytes)
            .map(|s| parse_rels(&s, "ppt"))
            .unwrap_or_default()
    } else {
        std::collections::HashMap::new()
    };

    let ordered_slide_paths: Vec<String> = parse_slide_rids(&pres_xml)
        .into_iter()
        .filter_map(|rid| pres_rels.get(&rid).cloned())
        .collect();

    let mut blocks = Vec::new();
    let mut images = Vec::new();
    let mut total_img_bytes = 0usize;

    for (slide_idx, slide_path) in ordered_slide_paths.iter().enumerate() {
        let Some(slide_bytes) =
            read_zip_entry_bounded(&mut archive, slide_path, limits, &mut total_read)?
        else {
            continue;
        };
        let slide_xml = String::from_utf8(slide_bytes).map_err(|_| {
            SopIngestionError::new(
                SopIngestionErrorCode::CorruptFile,
                format!("slide '{slide_path}' is not valid UTF-8"),
            )
        })?;

        let (rels_path, base_dir) = slide_rels_path(slide_path);
        let slide_rels = if let Some(rb) =
            read_zip_entry_bounded(&mut archive, &rels_path, limits, &mut total_read)?
        {
            String::from_utf8(rb)
                .map(|s| parse_rels(&s, &base_dir))
                .unwrap_or_default()
        } else {
            std::collections::HashMap::new()
        };

        let heading = format!("Slide {}", slide_idx + 1);
        let section_path = vec![heading.clone()];
        let heading_idx = blocks.len();
        blocks.push(ParsedBlock {
            block_index: heading_idx,
            block_type: BlockType::Heading,
            section_path: section_path.clone(),
            section_heading: heading.clone(),
            text: heading.clone(),
        });

        let mut reader = Reader::from_str(&slide_xml);
        let mut buf = Vec::new();
        let mut in_p = false;
        let mut in_t = false;
        let mut para = String::new();
        let mut slide_rids = Vec::new();

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(ref e)) => match local_name(e.name().as_ref()) {
                    b"p" => {
                        in_p = true;
                        para.clear();
                    }
                    b"t" if in_p => in_t = true,
                    b"blip" => {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == b"embed" {
                                if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                    slide_rids.push(v.into_owned());
                                }
                            }
                        }
                    }
                    _ => {}
                },
                Ok(Event::Empty(ref e)) => match local_name(e.name().as_ref()) {
                    b"br" if in_p => para.push('\n'),
                    b"blip" => {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == b"embed" {
                                if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                    slide_rids.push(v.into_owned());
                                }
                            }
                        }
                    }
                    _ => {}
                },
                Ok(Event::Text(ref e)) if in_t => {
                    if let Ok(t) = e.xml_content(XmlVersion::Implicit1_0) {
                        para.push_str(&t);
                    }
                }
                Ok(Event::GeneralRef(ref e)) if in_t => {
                    if let Some(resolved) = resolve_general_ref(e) {
                        para.push_str(&resolved);
                    }
                }
                Ok(Event::End(ref e)) => match local_name(e.name().as_ref()) {
                    b"t" => in_t = false,
                    b"p" if in_p => {
                        in_p = false;
                        let trimmed = para.trim();
                        if !trimmed.is_empty() {
                            let idx = blocks.len();
                            blocks.push(ParsedBlock {
                                block_index: idx,
                                block_type: BlockType::Paragraph,
                                section_path: section_path.clone(),
                                section_heading: heading.clone(),
                                text: trimmed.to_string(),
                            });
                        }
                    }
                    _ => {}
                },
                Ok(Event::Eof) => break,
                Err(_) => {
                    return Err(SopIngestionError::new(
                        SopIngestionErrorCode::CorruptFile,
                        format!("malformed XML in '{slide_path}'"),
                    ));
                }
                _ => {}
            }
            buf.clear();
        }

        let anchor_block = blocks.len().saturating_sub(1);
        for rid in slide_rids {
            let Some(media_zip_path) = slide_rels.get(&rid) else {
                continue;
            };
            let Some(raw) =
                read_zip_entry_bounded(&mut archive, media_zip_path, limits, &mut total_read)?
            else {
                continue;
            };
            let Some((norm_bytes, ext, mime)) = normalize_image_bytes(&raw, media_zip_path) else {
                continue;
            };
            check_image_budget(images.len(), norm_bytes.len(), &mut total_img_bytes, limits)?;
            let order_index = images.len();
            images.push(ParsedImage {
                order_index,
                block_index: anchor_block,
                section_path: section_path.clone(),
                section_heading: heading.clone(),
                filename: format!("img{order_index}.{ext}"),
                mime_type: mime,
                data: norm_bytes,
            });
        }
    }

    if blocks.is_empty() && images.is_empty() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::EmptyFile,
            "PPTX contains no slides or images",
        ));
    }

    Ok(ParsedDocument {
        source_filename: source_filename.to_string(),
        source_file_sha256: source_file_sha256.to_string(),
        blocks,
        images,
    })
}
