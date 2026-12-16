use crate::parser::{
    check_image_budget, normalize_image_bytes, open_checked_zip, read_zip_entry_bounded,
    ResourceLimits,
};
use calamine::{Data, Reader, Xlsx};
use sop_core::{
    BlockType, ParsedBlock, ParsedDocument, ParsedImage, SopIngestionError, SopIngestionErrorCode,
};
use std::io::Cursor;

fn format_cell(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Float(f) => {
            if f.fract() == 0.0 && *f >= (i64::MIN as f64) && *f <= (i64::MAX as f64) {
                format!("{}", *f as i64)
            } else {
                format!("{f}")
            }
        }
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) => format!("{dt}"),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.trim().to_string(),
        Data::Error(e) => format!("#ERR:{e:?}"),
    }
}

fn format_sheet_markdown(rows: &[Vec<String>]) -> String {
    let max_non_empty_col = rows
        .iter()
        .filter_map(|r| r.iter().rposition(|c| !c.is_empty()).map(|i| i + 1))
        .max()
        .unwrap_or(0);
    if max_non_empty_col == 0 {
        return String::new();
    }

    let mut lines = Vec::new();
    for row in rows {
        let trimmed: Vec<String> = (0..max_non_empty_col)
            .map(|c| {
                row.get(c)
                    .map(|s| s.replace('|', "\\|").replace('\n', " ").trim().to_string())
                    .unwrap_or_default()
            })
            .collect();
        if trimmed.iter().all(|c| c.is_empty()) {
            continue;
        }
        lines.push(format!("| {} |", trimmed.join(" | ")));
        if lines.len() == 1 {
            let sep = vec!["---"; max_non_empty_col];
            lines.push(format!("| {} |", sep.join(" | ")));
        }
    }
    lines.join("\n")
}

pub fn parse_xlsx(
    bytes: &[u8],
    source_filename: &str,
    source_file_sha256: &str,
    limits: &ResourceLimits,
) -> Result<ParsedDocument, SopIngestionError> {
    // 1. Validate ZIP structure, uncompressed byte limits, and collect xl/media/* images.
    let mut archive = open_checked_zip(bytes, limits)?;
    let mut total_read = 0u64;
    let entry_names: Vec<String> = (0..archive.len())
        .filter_map(|i| {
            archive
                .by_index(i)
                .ok()
                .and_then(|f| f.name().ok().map(|n| n.into_owned()))
        })
        .collect();

    let mut media_names: Vec<String> = entry_names
        .iter()
        .filter(|n| n.starts_with("xl/media/") && !n.ends_with('/'))
        .cloned()
        .collect();
    media_names.sort();

    // Enforce total uncompressed entry budget across all entries before calamine opens it.
    for name in &entry_names {
        let _ = read_zip_entry_bounded(&mut archive, name, limits, &mut total_read)?;
    }

    // 2. Parse sheets via calamine with strict cell limit.
    let mut workbook = Xlsx::new(Cursor::new(bytes)).map_err(|_| {
        SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            "failed to open XLSX workbook",
        )
    })?;

    let sheet_names = workbook.sheet_names();
    let mut blocks = Vec::new();
    let mut total_cells = 0usize;

    for sheet in sheet_names {
        let range = match workbook.worksheet_range(&sheet) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let mut sheet_rows: Vec<Vec<String>> = Vec::new();
        for row in range.rows() {
            total_cells = total_cells.saturating_add(row.len());
            if total_cells > limits.max_xlsx_cells {
                return Err(SopIngestionError::new(
                    SopIngestionErrorCode::ResourceLimitExceeded,
                    format!("XLSX cell count exceeds limit {}", limits.max_xlsx_cells),
                ));
            }
            sheet_rows.push(row.iter().map(format_cell).collect());
        }

        let md = format_sheet_markdown(&sheet_rows);
        if !md.is_empty() {
            let section_path = vec![sheet.clone()];
            let h_idx = blocks.len();
            blocks.push(ParsedBlock {
                block_index: h_idx,
                block_type: BlockType::Heading,
                section_path: section_path.clone(),
                section_heading: sheet.clone(),
                text: sheet.clone(),
            });
            let t_idx = blocks.len();
            blocks.push(ParsedBlock {
                block_index: t_idx,
                block_type: BlockType::Table,
                section_path,
                section_heading: sheet,
                text: md,
            });
        }
    }

    // 3. Extract xl/media/* embedded images.
    let mut images = Vec::new();
    let mut total_img_bytes = 0usize;
    let anchor_block = blocks.len().saturating_sub(1);
    let anchor_heading = blocks
        .last()
        .map(|b| b.section_heading.clone())
        .unwrap_or_default();
    let anchor_path = blocks
        .last()
        .map(|b| b.section_path.clone())
        .unwrap_or_default();

    let mut media_read = 0u64;
    for media_path in media_names {
        let Some(raw) = read_zip_entry_bounded(&mut archive, &media_path, limits, &mut media_read)?
        else {
            continue;
        };
        let Some((norm_bytes, ext, mime)) = normalize_image_bytes(&raw, &media_path) else {
            continue;
        };
        check_image_budget(images.len(), norm_bytes.len(), &mut total_img_bytes, limits)?;
        let order_index = images.len();
        images.push(ParsedImage {
            order_index,
            block_index: anchor_block,
            section_path: anchor_path.clone(),
            section_heading: anchor_heading.clone(),
            filename: format!("img{order_index}.{ext}"),
            mime_type: mime,
            data: norm_bytes,
        });
    }

    if blocks.is_empty() && images.is_empty() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::EmptyFile,
            "XLSX workbook contains no cells or images",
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
mod tests {
    use super::*;

    #[test]
    fn m1_xlsx_skips_blank_and_whitespace_rows_and_escapes_pipes() {
        let rows = vec![
            vec!["   ".to_string(), "\t".to_string()],
            vec!["".to_string(), "".to_string()],
            vec!["Col|A".to_string(), "Col B".to_string()],
            vec!["Val 1".to_string(), "Val|2".to_string()],
        ];
        let md = format_sheet_markdown(&rows);
        let lines: Vec<&str> = md.lines().collect();
        assert_eq!(lines.len(), 3, "expected header + sep + 1 data row: {md}");
        assert_eq!(lines[0], "| Col\\|A | Col B |");
        assert_eq!(lines[1], "| --- | --- |");
        assert_eq!(lines[2], "| Val 1 | Val\\|2 |");
    }
}
