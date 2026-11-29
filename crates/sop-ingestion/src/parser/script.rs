use encoding_rs::{Encoding, WINDOWS_1252};
use sop_core::{BlockType, ParsedBlock, ParsedDocument, SopIngestionError, SopIngestionErrorCode};

fn looks_binary_without_bom(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(8192)];
    if sample.contains(&0x00) {
        return true;
    }
    let bad_ctrl = sample
        .iter()
        .filter(|&&b| b < 0x09 || (0x0E..=0x1F).contains(&b))
        .count();
    bad_ctrl * 10 > sample.len()
}

pub(crate) fn decode_text_bytes(bytes: &[u8]) -> Result<String, SopIngestionError> {
    if let Some((enc, bom_len)) = Encoding::for_bom(bytes) {
        let (decoded, _, _) = enc.decode(&bytes[bom_len..]);
        if decoded.contains('\0') {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::CorruptFile,
                "BOM-decoded text contains NUL bytes",
            ));
        }
        return Ok(decoded.replace("\r\n", "\n"));
    }

    if looks_binary_without_bom(bytes) {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            "binary content masquerading as text/script file",
        ));
    }

    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return Ok(utf8.replace("\r\n", "\n"));
    }

    let (decoded, _, _) = WINDOWS_1252.decode(bytes);
    Ok(decoded.replace("\r\n", "\n"))
}

fn parse_markdown_blocks(text: &str) -> Vec<ParsedBlock> {
    let mut blocks: Vec<ParsedBlock> = Vec::new();
    let mut section_path: Vec<String> = Vec::new();
    let mut section_heading = String::new();

    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = if trimmed.starts_with("```") {
                "```"
            } else {
                "~~~"
            };
            let mut code_lines = vec![line];
            i += 1;
            while i < lines.len() {
                code_lines.push(lines[i]);
                let closing = lines[i].trim().starts_with(fence);
                i += 1;
                if closing {
                    break;
                }
            }
            let idx = blocks.len();
            blocks.push(ParsedBlock {
                block_index: idx,
                block_type: BlockType::CodeCli,
                section_path: section_path.clone(),
                section_heading: section_heading.clone(),
                text: code_lines.join("\n"),
            });
            continue;
        }

        // ATX Heading
        if trimmed.starts_with('#') {
            let hashes = trimmed.chars().take_while(|&c| c == '#').count();
            if (1..=6).contains(&hashes) {
                let rest = trimmed[hashes..].trim();
                if !rest.is_empty() {
                    let level = hashes - 1;
                    let target_len = level.min(section_path.len());
                    section_path.truncate(target_len);
                    section_path.push(rest.to_string());
                    section_heading = rest.to_string();

                    let idx = blocks.len();
                    blocks.push(ParsedBlock {
                        block_index: idx,
                        block_type: BlockType::Heading,
                        section_path: section_path.clone(),
                        section_heading: section_heading.clone(),
                        text: rest.to_string(),
                    });
                    i += 1;
                    continue;
                }
            }
        }

        // Markdown Table
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let mut tbl_lines = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim();
                if t.starts_with('|') && t.ends_with('|') {
                    tbl_lines.push(t);
                    i += 1;
                } else {
                    break;
                }
            }
            let idx = blocks.len();
            blocks.push(ParsedBlock {
                block_index: idx,
                block_type: BlockType::Table,
                section_path: section_path.clone(),
                section_heading: section_heading.clone(),
                text: tbl_lines.join("\n"),
            });
            continue;
        }

        // Regular paragraph until blank line or structural marker
        let mut para_lines = Vec::new();
        while i < lines.len() {
            let t = lines[i].trim();
            if t.is_empty()
                || t.starts_with("```")
                || t.starts_with("~~~")
                || t.starts_with('#')
                || (t.starts_with('|') && t.ends_with('|'))
            {
                break;
            }
            para_lines.push(lines[i]);
            i += 1;
        }
        let body = para_lines.join("\n").trim().to_string();
        if !body.is_empty() {
            let idx = blocks.len();
            blocks.push(ParsedBlock {
                block_index: idx,
                block_type: BlockType::Paragraph,
                section_path: section_path.clone(),
                section_heading: section_heading.clone(),
                text: body,
            });
        }
    }

    blocks
}

pub fn parse_script_or_markdown(
    bytes: &[u8],
    ext: &str,
    source_filename: &str,
    source_file_sha256: &str,
) -> Result<ParsedDocument, SopIngestionError> {
    let text = decode_text_bytes(bytes)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::EmptyFile,
            "text/script file contains only whitespace",
        ));
    }

    let blocks = if ext == "md" {
        parse_markdown_blocks(&text)
    } else {
        vec![ParsedBlock {
            block_index: 0,
            block_type: BlockType::CodeCli,
            section_path: vec![source_filename.to_string()],
            section_heading: source_filename.to_string(),
            text: trimmed.to_string(),
        }]
    };

    if blocks.is_empty() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::EmptyFile,
            "document yielded zero parsed blocks",
        ));
    }

    Ok(ParsedDocument {
        source_filename: source_filename.to_string(),
        source_file_sha256: source_file_sha256.to_string(),
        blocks,
        images: Vec::new(),
    })
}
