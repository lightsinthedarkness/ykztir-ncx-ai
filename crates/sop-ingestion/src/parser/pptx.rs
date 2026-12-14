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

fn format_markdown_table(rows: &[Vec<String>]) -> Option<String> {
    let non_empty: Vec<Vec<String>> = rows
        .iter()
        .filter(|r| r.iter().any(|c| !c.trim().is_empty()))
        .cloned()
        .collect();
    if non_empty.is_empty() {
        return None;
    }
    let col_count = non_empty.iter().map(Vec::len).max().unwrap_or(0);
    if col_count == 0 {
        return None;
    }
    let mut lines = Vec::with_capacity(non_empty.len() + 1);
    for (idx, row) in non_empty.iter().enumerate() {
        let mut cells = Vec::with_capacity(col_count);
        for c in 0..col_count {
            let val = row
                .get(c)
                .map(|s| s.trim().replace('|', "\\|").replace('\n', " "))
                .unwrap_or_default();
            cells.push(val);
        }
        lines.push(format!("| {} |", cells.join(" | ")));
        if idx == 0 {
            let sep = vec!["---"; col_count].join(" | ");
            lines.push(format!("| {sep} |"));
        }
    }
    Some(lines.join("\n"))
}

fn parse_notes_text(notes_xml: &str) -> String {
    let mut reader = Reader::from_str(notes_xml);
    let mut buf = Vec::new();
    let mut in_p = false;
    let mut in_t = false;
    let mut para = String::new();
    let mut paragraphs = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match local_name(e.name().as_ref()) {
                b"p" => {
                    in_p = true;
                    para.clear();
                }
                b"t" if in_p => in_t = true,
                _ => {}
            },
            Ok(Event::Empty(ref e)) if local_name(e.name().as_ref()) == b"br" && in_p => {
                para.push('\n');
            }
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
                    // Skip lone slide-number placeholders in notes slides.
                    if !trimmed.is_empty() && !trimmed.chars().all(|c| c.is_ascii_digit()) {
                        paragraphs.push(trimmed.to_string());
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    paragraphs.join("\n")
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

        let base_heading = format!("Slide {}", slide_idx + 1);
        let slide_start_block = blocks.len();
        blocks.push(ParsedBlock {
            block_index: slide_start_block,
            block_type: BlockType::Heading,
            section_path: vec![base_heading.clone()],
            section_heading: base_heading.clone(),
            text: base_heading.clone(),
        });

        let mut reader = Reader::from_str(&slide_xml);
        let mut buf = Vec::new();
        let mut in_sp = false;
        let mut sp_is_title = false;
        let mut slide_title: Option<String> = None;
        let mut in_tbl = false;
        let mut tbl_rows: Vec<Vec<String>> = Vec::new();
        let mut cur_row: Vec<String> = Vec::new();
        let mut in_tc = false;
        let mut cell_paras: Vec<String> = Vec::new();
        let mut in_p = false;
        let mut in_t = false;
        let mut para = String::new();
        let mut slide_rids = Vec::new();

        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(ref e)) => match local_name(e.name().as_ref()) {
                    b"sp" => {
                        in_sp = true;
                        sp_is_title = false;
                    }
                    b"ph" if in_sp => {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == b"type" {
                                if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                    if matches!(v.as_ref(), "title" | "ctrTitle") {
                                        sp_is_title = true;
                                    }
                                }
                            }
                        }
                    }
                    b"tbl" => {
                        in_tbl = true;
                        tbl_rows.clear();
                    }
                    b"tr" if in_tbl => {
                        cur_row.clear();
                    }
                    b"tc" if in_tbl => {
                        in_tc = true;
                        cell_paras.clear();
                    }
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
                    b"ph" if in_sp => {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == b"type" {
                                if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                    if matches!(v.as_ref(), "title" | "ctrTitle") {
                                        sp_is_title = true;
                                    }
                                }
                            }
                        }
                    }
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
                    b"sp" => {
                        in_sp = false;
                        sp_is_title = false;
                    }
                    b"t" => in_t = false,
                    b"p" if in_p => {
                        in_p = false;
                        let trimmed = para.trim();
                        if !trimmed.is_empty() {
                            if in_tc {
                                cell_paras.push(trimmed.to_string());
                            } else {
                                if sp_is_title && slide_title.is_none() {
                                    let compact: String =
                                        trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
                                    if !compact.is_empty() {
                                        slide_title = Some(compact);
                                    }
                                }
                                let idx = blocks.len();
                                blocks.push(ParsedBlock {
                                    block_index: idx,
                                    block_type: BlockType::Paragraph,
                                    section_path: vec![base_heading.clone()],
                                    section_heading: base_heading.clone(),
                                    text: trimmed.to_string(),
                                });
                            }
                        }
                    }
                    b"tc" if in_tc => {
                        in_tc = false;
                        cur_row.push(cell_paras.join(" "));
                    }
                    b"tr" if in_tbl => {
                        if !cur_row.is_empty() {
                            tbl_rows.push(std::mem::take(&mut cur_row));
                        }
                    }
                    b"tbl" if in_tbl => {
                        in_tbl = false;
                        if let Some(md) = format_markdown_table(&tbl_rows) {
                            let idx = blocks.len();
                            blocks.push(ParsedBlock {
                                block_index: idx,
                                block_type: BlockType::Table,
                                section_path: vec![base_heading.clone()],
                                section_heading: base_heading.clone(),
                                text: md,
                            });
                        }
                        tbl_rows.clear();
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

        // Parse optional speaker notes referenced by this slide's rels.
        let mut notes_paths: Vec<String> = slide_rels
            .values()
            .filter(|p| p.contains("notesSlides/") && p.ends_with(".xml"))
            .cloned()
            .collect();
        notes_paths.sort();
        notes_paths.dedup();
        for notes_path in notes_paths {
            if let Some(notes_bytes) =
                read_zip_entry_bounded(&mut archive, &notes_path, limits, &mut total_read)?
            {
                if let Ok(notes_xml) = String::from_utf8(notes_bytes) {
                    let notes_text = parse_notes_text(&notes_xml);
                    if !notes_text.is_empty() {
                        let idx = blocks.len();
                        blocks.push(ParsedBlock {
                            block_index: idx,
                            block_type: BlockType::Paragraph,
                            section_path: vec![base_heading.clone()],
                            section_heading: base_heading.clone(),
                            text: format!("[Catatan Slide] {notes_text}"),
                        });
                    }
                }
            }
        }

        // Resolve slide heading with extracted title placeholder if present.
        let heading = match slide_title {
            Some(t) if t.chars().count() <= 120 => format!("{base_heading}: {t}"),
            Some(t) => {
                let trunc: String = t.chars().take(120).collect();
                format!("{base_heading}: {trunc}")
            }
            None => base_heading,
        };
        let section_path = vec![heading.clone()];
        for b in &mut blocks[slide_start_block..] {
            b.section_heading = heading.clone();
            b.section_path = section_path.clone();
        }
        if let Some(first) = blocks.get_mut(slide_start_block) {
            first.text = heading.clone();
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
