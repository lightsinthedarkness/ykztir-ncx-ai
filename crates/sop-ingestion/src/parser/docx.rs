use crate::parser::{
    check_image_budget, local_name, normalize_image_bytes, open_checked_zip, parse_rels,
    read_zip_entry_bounded, resolve_general_ref, ResourceLimits,
};
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use sop_core::{
    BlockType, ParsedBlock, ParsedDocument, ParsedImage, SopIngestionError, SopIngestionErrorCode,
};
use std::collections::HashMap;
use std::io::Cursor;
use zip::ZipArchive;

fn parse_styles_outline_levels(xml: &str) -> HashMap<String, usize> {
    let mut levels = HashMap::new();
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut current_style_id: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) if local_name(e.name().as_ref()) == b"style" => {
                current_style_id = None;
                for attr in e.attributes().flatten() {
                    if local_name(attr.key.as_ref()) == b"styleId" {
                        if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                            current_style_id = Some(v.into_owned());
                        }
                    }
                }
            }
            Ok(Event::Empty(ref e)) | Ok(Event::Start(ref e))
                if local_name(e.name().as_ref()) == b"outlineLvl" =>
            {
                if let Some(ref sid) = current_style_id {
                    for attr in e.attributes().flatten() {
                        if local_name(attr.key.as_ref()) == b"val" {
                            if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                if let Ok(lvl) = v.parse::<usize>() {
                                    levels.insert(sid.clone(), lvl);
                                }
                            }
                        }
                    }
                }
            }
            Ok(Event::End(ref e)) if local_name(e.name().as_ref()) == b"style" => {
                current_style_id = None;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    levels
}

fn infer_heading_level(
    style_id: Option<&str>,
    inline_outline: Option<usize>,
    style_levels: &HashMap<String, usize>,
) -> Option<usize> {
    if let Some(lvl) = inline_outline {
        return Some(lvl);
    }
    let sid = style_id?;
    if let Some(&lvl) = style_levels.get(sid) {
        return Some(lvl);
    }
    let lower = sid.to_ascii_lowercase();
    if lower == "title" {
        return Some(0);
    }
    if let Some(rest) = lower.strip_prefix("heading") {
        if let Ok(n) = rest.trim().parse::<usize>() {
            return Some(n.saturating_sub(1));
        }
    }
    None
}

fn update_section_path(path: &mut Vec<String>, level: usize, heading: &str) {
    let target_len = level.min(path.len());
    path.truncate(target_len);
    path.push(heading.to_string());
}

fn format_markdown_table(rows: &[Vec<String>]) -> String {
    let max_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if max_cols == 0 || rows.is_empty() {
        return String::new();
    }
    let mut lines = Vec::with_capacity(rows.len() + 1);
    for (idx, row) in rows.iter().enumerate() {
        let mut cells = Vec::with_capacity(max_cols);
        for c in 0..max_cols {
            let val = row.get(c).map(String::as_str).unwrap_or("");
            cells.push(
                val.replace('|', "\\|")
                    .replace('\n', " ")
                    .trim()
                    .to_string(),
            );
        }
        lines.push(format!("| {} |", cells.join(" | ")));
        if idx == 0 {
            let sep: Vec<&str> = vec!["---"; max_cols];
            lines.push(format!("| {} |", sep.join(" | ")));
        }
    }
    lines.join("\n")
}

#[derive(Default)]
struct ParaState {
    text: String,
    style: Option<String>,
    outline: Option<usize>,
    rids: Vec<String>,
    in_text: bool,
}

struct ImageCollector<'a> {
    archive: &'a mut ZipArchive<Cursor<&'a [u8]>>,
    rels: &'a HashMap<String, String>,
    limits: &'a ResourceLimits,
    total_read: &'a mut u64,
    total_img_bytes: usize,
    images: Vec<ParsedImage>,
}

impl<'a> ImageCollector<'a> {
    fn collect_rid(
        &mut self,
        rid: &str,
        block_index: usize,
        section_path: &[String],
        section_heading: &str,
    ) -> Result<(), SopIngestionError> {
        let Some(zip_path) = self.rels.get(rid) else {
            return Ok(());
        };
        let Some(raw_bytes) =
            read_zip_entry_bounded(self.archive, zip_path, self.limits, self.total_read)?
        else {
            return Ok(());
        };
        let Some((norm_bytes, ext, mime)) = normalize_image_bytes(&raw_bytes, zip_path) else {
            return Ok(());
        };
        check_image_budget(
            self.images.len(),
            norm_bytes.len(),
            &mut self.total_img_bytes,
            self.limits,
        )?;
        let order_index = self.images.len();
        self.images.push(ParsedImage {
            order_index,
            block_index,
            section_path: section_path.to_vec(),
            section_heading: section_heading.to_string(),
            filename: format!("img{order_index}.{ext}"),
            mime_type: mime,
            data: norm_bytes,
        });
        Ok(())
    }
}

pub fn parse_docx(
    bytes: &[u8],
    source_filename: &str,
    source_file_sha256: &str,
    limits: &ResourceLimits,
) -> Result<ParsedDocument, SopIngestionError> {
    let mut archive = open_checked_zip(bytes, limits)?;
    let mut total_read = 0u64;

    let doc_bytes =
        read_zip_entry_bounded(&mut archive, "word/document.xml", limits, &mut total_read)?
            .ok_or_else(|| {
                SopIngestionError::new(
                    SopIngestionErrorCode::CorruptFile,
                    "DOCX archive missing word/document.xml",
                )
            })?;
    let doc_xml = String::from_utf8(doc_bytes).map_err(|_| {
        SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            "word/document.xml is not valid UTF-8",
        )
    })?;

    let style_levels = if let Some(s_bytes) =
        read_zip_entry_bounded(&mut archive, "word/styles.xml", limits, &mut total_read)?
    {
        String::from_utf8(s_bytes)
            .map(|s| parse_styles_outline_levels(&s))
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let rels = if let Some(r_bytes) = read_zip_entry_bounded(
        &mut archive,
        "word/_rels/document.xml.rels",
        limits,
        &mut total_read,
    )? {
        String::from_utf8(r_bytes)
            .map(|s| parse_rels(&s, "word"))
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let mut blocks: Vec<ParsedBlock> = Vec::new();
    let mut section_path: Vec<String> = Vec::new();
    let mut section_heading = String::new();

    let mut collector = ImageCollector {
        archive: &mut archive,
        rels: &rels,
        limits,
        total_read: &mut total_read,
        total_img_bytes: 0,
        images: Vec::new(),
    };

    let mut reader = Reader::from_str(&doc_xml);
    let mut buf = Vec::new();

    let mut fallback_depth = 0usize;
    let mut table_depth = 0usize;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut table_rids: Vec<String> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut in_cell = false;
    let mut cell_parts: Vec<String> = Vec::new();

    // Stack supports nested `<w:p>` inside textboxes (`<w:txbxContent>`) without clobbering outer paragraphs.
    let mut para_stack: Vec<ParaState> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                if name == b"Fallback" {
                    fallback_depth += 1;
                    buf.clear();
                    continue;
                }
                if fallback_depth > 0 {
                    buf.clear();
                    continue;
                }
                match name {
                    b"tbl" => {
                        table_depth += 1;
                        if table_depth == 1 {
                            table_rows.clear();
                            table_rids.clear();
                        }
                    }
                    b"tr" if table_depth == 1 => {
                        current_row.clear();
                    }
                    b"tc" if table_depth == 1 => {
                        in_cell = true;
                        cell_parts.clear();
                    }
                    b"p" => {
                        para_stack.push(ParaState::default());
                    }
                    b"t" => {
                        if let Some(cur) = para_stack.last_mut() {
                            cur.in_text = true;
                        }
                    }
                    b"pStyle" => {
                        if let Some(cur) = para_stack.last_mut() {
                            for attr in e.attributes().flatten() {
                                if local_name(attr.key.as_ref()) == b"val" {
                                    if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                        cur.style = Some(v.into_owned());
                                    }
                                }
                            }
                        }
                    }
                    b"outlineLvl" => {
                        if let Some(cur) = para_stack.last_mut() {
                            for attr in e.attributes().flatten() {
                                if local_name(attr.key.as_ref()) == b"val" {
                                    if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                        cur.outline = v.parse::<usize>().ok();
                                    }
                                }
                            }
                        }
                    }
                    b"blip" => {
                        if let Some(cur) = para_stack.last_mut() {
                            for attr in e.attributes().flatten() {
                                if local_name(attr.key.as_ref()) == b"embed" {
                                    if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                        cur.rids.push(v.into_owned());
                                    }
                                }
                            }
                        }
                    }
                    b"imagedata" => {
                        if let Some(cur) = para_stack.last_mut() {
                            for attr in e.attributes().flatten() {
                                if local_name(attr.key.as_ref()) == b"id" {
                                    if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                        cur.rids.push(v.into_owned());
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                if fallback_depth > 0 {
                    buf.clear();
                    continue;
                }
                match local_name(e.name().as_ref()) {
                    b"br" | b"cr" => {
                        if let Some(cur) = para_stack.last_mut() {
                            cur.text.push('\n');
                        }
                    }
                    b"tab" => {
                        if let Some(cur) = para_stack.last_mut() {
                            cur.text.push('\t');
                        }
                    }
                    b"pStyle" => {
                        if let Some(cur) = para_stack.last_mut() {
                            for attr in e.attributes().flatten() {
                                if local_name(attr.key.as_ref()) == b"val" {
                                    if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                        cur.style = Some(v.into_owned());
                                    }
                                }
                            }
                        }
                    }
                    b"outlineLvl" => {
                        if let Some(cur) = para_stack.last_mut() {
                            for attr in e.attributes().flatten() {
                                if local_name(attr.key.as_ref()) == b"val" {
                                    if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                        cur.outline = v.parse::<usize>().ok();
                                    }
                                }
                            }
                        }
                    }
                    b"blip" => {
                        if let Some(cur) = para_stack.last_mut() {
                            for attr in e.attributes().flatten() {
                                if local_name(attr.key.as_ref()) == b"embed" {
                                    if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                        cur.rids.push(v.into_owned());
                                    }
                                }
                            }
                        }
                    }
                    b"imagedata" => {
                        if let Some(cur) = para_stack.last_mut() {
                            for attr in e.attributes().flatten() {
                                if local_name(attr.key.as_ref()) == b"id" {
                                    if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                        cur.rids.push(v.into_owned());
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref e)) => {
                if fallback_depth == 0 {
                    if let Some(cur) = para_stack.last_mut() {
                        if cur.in_text {
                            if let Ok(t) = e.xml_content(XmlVersion::Implicit1_0) {
                                cur.text.push_str(&t);
                            }
                        }
                    }
                }
            }
            Ok(Event::GeneralRef(ref e)) => {
                if fallback_depth == 0 {
                    if let Some(cur) = para_stack.last_mut() {
                        if cur.in_text {
                            if let Some(resolved) = resolve_general_ref(e) {
                                cur.text.push_str(&resolved);
                            }
                        }
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                if name == b"Fallback" {
                    fallback_depth = fallback_depth.saturating_sub(1);
                    buf.clear();
                    continue;
                }
                if fallback_depth > 0 {
                    buf.clear();
                    continue;
                }
                match name {
                    b"t" => {
                        if let Some(cur) = para_stack.last_mut() {
                            cur.in_text = false;
                        }
                    }
                    b"p" => {
                        if let Some(para) = para_stack.pop() {
                            let trimmed = para.text.trim();
                            if table_depth > 0 && in_cell {
                                if !trimmed.is_empty() {
                                    cell_parts.push(trimmed.to_string());
                                }
                                table_rids.extend(para.rids);
                            } else {
                                if !trimmed.is_empty() {
                                    let block_index = blocks.len();
                                    if let Some(level) = infer_heading_level(
                                        para.style.as_deref(),
                                        para.outline,
                                        &style_levels,
                                    ) {
                                        update_section_path(&mut section_path, level, trimmed);
                                        section_heading = trimmed.to_string();
                                        blocks.push(ParsedBlock {
                                            block_index,
                                            block_type: BlockType::Heading,
                                            section_path: section_path.clone(),
                                            section_heading: section_heading.clone(),
                                            text: trimmed.to_string(),
                                        });
                                    } else {
                                        blocks.push(ParsedBlock {
                                            block_index,
                                            block_type: BlockType::Paragraph,
                                            section_path: section_path.clone(),
                                            section_heading: section_heading.clone(),
                                            text: trimmed.to_string(),
                                        });
                                    }
                                }
                                // Anchor images to the most recently emitted block (not the future next section!).
                                let anchor_idx = blocks.len().saturating_sub(1);
                                for rid in &para.rids {
                                    collector.collect_rid(
                                        rid,
                                        anchor_idx,
                                        &section_path,
                                        &section_heading,
                                    )?;
                                }
                            }
                        }
                    }
                    b"tc" if table_depth > 1 && in_cell => {
                        if !cell_parts.is_empty() {
                            cell_parts.push("|".to_string());
                        }
                    }
                    b"tr" if table_depth > 1 && in_cell => {
                        if cell_parts.last().is_some_and(|p| p == "|") {
                            cell_parts.pop();
                        }
                        if !cell_parts.is_empty() {
                            cell_parts.push(";".to_string());
                        }
                    }
                    b"tc" if table_depth == 1 && in_cell => {
                        in_cell = false;
                        while cell_parts.last().is_some_and(|p| p == "|" || p == ";") {
                            cell_parts.pop();
                        }
                        current_row.push(cell_parts.join(" "));
                    }
                    b"tr" if table_depth == 1 => {
                        if !current_row.is_empty() {
                            table_rows.push(std::mem::take(&mut current_row));
                        }
                    }
                    b"tbl" if table_depth > 0 => {
                        table_depth -= 1;
                        if table_depth == 0 {
                            let md = format_markdown_table(&table_rows);
                            if !md.is_empty() {
                                let block_index = blocks.len();
                                blocks.push(ParsedBlock {
                                    block_index,
                                    block_type: BlockType::Table,
                                    section_path: section_path.clone(),
                                    section_heading: section_heading.clone(),
                                    text: md,
                                });
                            }
                            let anchor_idx = blocks.len().saturating_sub(1);
                            for rid in std::mem::take(&mut table_rids) {
                                collector.collect_rid(
                                    &rid,
                                    anchor_idx,
                                    &section_path,
                                    &section_heading,
                                )?;
                            }
                            table_rows.clear();
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => {
                return Err(SopIngestionError::new(
                    SopIngestionErrorCode::CorruptFile,
                    "malformed XML in word/document.xml",
                ));
            }
            _ => {}
        }
        buf.clear();
    }

    if blocks.is_empty() && collector.images.is_empty() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::EmptyFile,
            "DOCX contains neither text blocks nor images",
        ));
    }

    Ok(ParsedDocument {
        source_filename: source_filename.to_string(),
        source_file_sha256: source_file_sha256.to_string(),
        blocks,
        images: collector.images,
    })
}

#[cfg(test)]
mod m1_docx_nested_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn m1_docx_nested_table_preserves_structure_and_image_anchor() {
        // Minimal 1x1 PNG bytes.
        let mut png_buf = Vec::new();
        let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut png_buf), image::ImageFormat::Png)
            .expect("png");

        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:t>OuterHeader</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>NestedCell</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Row1</w:t></w:r></w:p></w:tc>
        <w:tc>
          <w:tbl>
            <w:tr>
              <w:tc><w:p><w:r><w:t>InnerA</w:t></w:r></w:p></w:tc>
              <w:tc><w:p><w:r><w:t>InnerB</w:t></w:r></w:p></w:tc>
            </w:tr>
            <w:tr>
              <w:tc><w:p><w:r><w:t>InnerC</w:t></w:r></w:p></w:tc>
              <w:tc><w:p><w:r><w:t>InnerD</w:t></w:r><w:drawing><a:blip r:embed="rId1"/></w:drawing></w:p></w:tc>
            </w:tr>
          </w:tbl>
        </w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;

        let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/img1.png"/>
</Relationships>"#;

        let mut zip_bytes = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(Cursor::new(&mut zip_bytes));
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("word/document.xml", opts).expect("doc");
            zw.write_all(doc_xml.as_bytes()).expect("write doc");
            zw.start_file("word/_rels/document.xml.rels", opts)
                .expect("rels");
            zw.write_all(rels_xml.as_bytes()).expect("write rels");
            zw.start_file("word/media/img1.png", opts).expect("img");
            zw.write_all(&png_buf).expect("write img");
            zw.finish().expect("finish");
        }

        let parsed = parse_docx(
            &zip_bytes,
            "nested.docx",
            &"a".repeat(64),
            &ResourceLimits::default(),
        )
        .expect("parse nested docx");

        assert_eq!(parsed.blocks.len(), 1);
        assert_eq!(parsed.blocks[0].block_type, BlockType::Table);
        let text = &parsed.blocks[0].text;
        assert!(
            text.contains("InnerA")
                && text.contains("InnerB")
                && text.contains("InnerC")
                && text.contains("InnerD"),
            "nested cell values missing: {text}"
        );
        assert!(
            text.contains(';'),
            "nested table row separator missing: {text}"
        );
        assert_eq!(
            parsed.images.len(),
            1,
            "embedded table image must be extracted"
        );
        assert_eq!(
            parsed.images[0].block_index, 0,
            "embedded image must anchor to table block 0"
        );
    }
}
