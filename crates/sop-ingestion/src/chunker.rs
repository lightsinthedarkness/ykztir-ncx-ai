use sop_core::{
    scrub_secrets, sha256_text, BlockType, ExtractedAsset, ParsedBlock, ParsedDocument, SopChunk,
    SopMetadata,
};

#[derive(Debug, Clone)]
pub struct ChunkerConfig {
    pub max_chars: usize,
    pub overlap_chars: usize,
    pub max_atomic_chars: usize,
}

impl Default for ChunkerConfig {
    fn default() -> Self {
        Self {
            max_chars: 1200,
            overlap_chars: 150,
            max_atomic_chars: 4800,
        }
    }
}

fn looks_like_code_or_cli(text: &str) -> bool {
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let cli_prefixes = [
            "/opt/",
            "keytool ",
            "chmod ",
            "chown ",
            "systemctl ",
            "srvrmgr",
            "opmnctl",
            "export ",
            "curl ",
            "sudo ",
            "#!/",
            "select ",
            "alter ",
            "create ",
            "update ",
            "insert ",
            "delete ",
            "drop ",
        ];
        if cli_prefixes.iter().any(|p| lower.starts_with(p)) {
            return true;
        }
        if line.starts_with('<') && line.ends_with('>') && line.len() >= 4 {
            return true;
        }
    }
    false
}

fn effective_block_type(block: &ParsedBlock) -> BlockType {
    match block.block_type {
        BlockType::Paragraph if looks_like_code_or_cli(&block.text) => BlockType::CodeCli,
        other => other,
    }
}

fn tail_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    let raw_start = chars.len() - max_chars;
    // Avoid slicing mid-word when whitespace exists in the first 35% of the tail window.
    let search_limit = (raw_start + (max_chars * 35) / 100).min(chars.len());
    let start = if raw_start > 0 && !chars[raw_start - 1].is_whitespace() {
        (raw_start..search_limit)
            .find(|&i| chars[i].is_whitespace())
            .map(|ws| ws + 1)
            .unwrap_or(raw_start)
    } else {
        raw_start
    };
    chars[start..]
        .iter()
        .collect::<String>()
        .trim_start()
        .to_string()
}

fn split_prose_by_chars(text: &str, max_chars: usize, overlap_chars: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || max_chars == 0 {
        return Vec::new();
    }
    if chars.len() <= max_chars {
        return vec![text.to_string()];
    }

    let eff_overlap = overlap_chars.min(max_chars / 2);
    let mut parts = Vec::new();
    let mut start = 0usize;

    while start < chars.len() {
        let mut end = (start + max_chars).min(chars.len());
        if end < chars.len() {
            // Try breaking cleanly on whitespace within the last 25% of the window.
            let min_break = start + (max_chars * 3) / 4;
            if let Some(ws) = (min_break..end).rev().find(|&i| chars[i].is_whitespace()) {
                end = ws;
            }
        }
        let slice: String = chars[start..end].iter().collect();
        let trimmed = slice.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed.to_string());
        }
        if end >= chars.len() {
            break;
        }
        let next_start = end.saturating_sub(eff_overlap);
        start = if next_start <= start { end } else { next_start };
    }

    parts
}

fn split_table_by_newlines(text: &str, max_atomic_chars: usize) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    // Detect Markdown table header + separator rows (`| ... |` + `| --- | ...`).
    if lines.len() >= 3
        && lines[0].trim_start().starts_with('|')
        && lines[1].trim_start().starts_with('|')
        && lines[1].contains("---")
    {
        let header_block = format!("{}\n{}", lines[0], lines[1]);
        let header_chars = header_block.chars().count();
        if header_chars + 16 < max_atomic_chars {
            let mut parts = Vec::new();
            let mut current = header_block.clone();
            let mut current_chars = header_chars;
            let mut has_data_row = false;

            for line in &lines[2..] {
                let line_chars = line.chars().count();
                let added = line_chars + 1;
                if has_data_row && current_chars + added > max_atomic_chars {
                    parts.push(current);
                    current = header_block.clone();
                    current_chars = header_chars;
                }
                current.push('\n');
                current.push_str(line);
                current_chars += added;
                has_data_row = true;
            }
            if has_data_row {
                parts.push(current);
            }
            if !parts.is_empty() {
                return parts;
            }
        }
    }
    split_atomic_by_newlines(text, max_atomic_chars)
}

fn split_atomic_by_newlines(text: &str, max_atomic_chars: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;

    for line in text.lines() {
        let line_chars = line.chars().count();
        let added = if current.is_empty() {
            line_chars
        } else {
            line_chars + 1
        };

        if !current.is_empty() && current_chars + added > max_atomic_chars {
            parts.push(std::mem::take(&mut current));
            current_chars = 0;
        }

        if !current.is_empty() {
            current.push('\n');
            current_chars += 1;
        }
        current.push_str(line);
        current_chars += line_chars;
    }

    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

struct DraftChunk {
    start_block: usize,
    end_block: usize,
    section_path: Vec<String>,
    section_heading: String,
    content: String,
    has_code_or_cli: bool,
    oversized_atomic_split: bool,
}

pub struct CommandSafeChunker {
    cfg: ChunkerConfig,
}

impl CommandSafeChunker {
    pub fn new(cfg: ChunkerConfig) -> Self {
        Self { cfg }
    }

    pub fn chunk_document(
        &self,
        metadata: &SopMetadata,
        doc: &ParsedDocument,
        assets: &[ExtractedAsset],
    ) -> Vec<SopChunk> {
        let mut drafts: Vec<DraftChunk> = Vec::new();

        // Active prose/mixed accumulator
        let mut cur_text = String::new();
        let mut cur_chars = 0usize;
        let mut cur_start_block: Option<usize> = None;
        let mut cur_end_block: usize = 0;
        let mut cur_section_path: Vec<String> = Vec::new();
        let mut cur_section_heading = String::new();
        let mut cur_has_code = false;
        let mut cur_has_atomic = false;

        let flush_current = |drafts: &mut Vec<DraftChunk>,
                             cur_text: &mut String,
                             cur_chars: &mut usize,
                             cur_start_block: &mut Option<usize>,
                             cur_end_block: usize,
                             cur_section_path: &Vec<String>,
                             cur_section_heading: &str,
                             cur_has_code: &mut bool,
                             cur_has_atomic: &mut bool| {
            let trimmed = cur_text.trim();
            if !trimmed.is_empty() {
                if let Some(sb) = *cur_start_block {
                    drafts.push(DraftChunk {
                        start_block: sb,
                        end_block: cur_end_block,
                        section_path: cur_section_path.clone(),
                        section_heading: cur_section_heading.to_string(),
                        content: trimmed.to_string(),
                        has_code_or_cli: *cur_has_code,
                        oversized_atomic_split: false,
                    });
                }
            }
            cur_text.clear();
            *cur_chars = 0;
            *cur_start_block = None;
            *cur_has_code = false;
            *cur_has_atomic = false;
        };

        for block in &doc.blocks {
            let scrubbed = scrub_secrets(&block.text);
            let trimmed = scrubbed.trim();
            if trimmed.is_empty() {
                continue;
            }

            let btype = effective_block_type(block);
            let is_atomic = matches!(btype, BlockType::CodeCli | BlockType::Table);
            let bchars = trimmed.chars().count();

            // Heading starts a clean section boundary if current accumulator already has body content.
            if btype == BlockType::Heading && !cur_text.is_empty() {
                flush_current(
                    &mut drafts,
                    &mut cur_text,
                    &mut cur_chars,
                    &mut cur_start_block,
                    cur_end_block,
                    &cur_section_path,
                    &cur_section_heading,
                    &mut cur_has_code,
                    &mut cur_has_atomic,
                );
            }

            if is_atomic {
                // Flush prose before an atomic block if combining would exceed max_chars.
                let needed = if cur_text.is_empty() {
                    bchars
                } else {
                    bchars + 2
                };
                if !cur_text.is_empty() && cur_chars + needed > self.cfg.max_chars {
                    flush_current(
                        &mut drafts,
                        &mut cur_text,
                        &mut cur_chars,
                        &mut cur_start_block,
                        cur_end_block,
                        &cur_section_path,
                        &cur_section_heading,
                        &mut cur_has_code,
                        &mut cur_has_atomic,
                    );
                }

                if bchars > self.cfg.max_atomic_chars {
                    // Split oversized atomic block cleanly on newline boundaries ONLY.
                    flush_current(
                        &mut drafts,
                        &mut cur_text,
                        &mut cur_chars,
                        &mut cur_start_block,
                        cur_end_block,
                        &cur_section_path,
                        &cur_section_heading,
                        &mut cur_has_code,
                        &mut cur_has_atomic,
                    );
                    let parts = if btype == BlockType::Table {
                        split_table_by_newlines(trimmed, self.cfg.max_atomic_chars)
                    } else {
                        split_atomic_by_newlines(trimmed, self.cfg.max_atomic_chars)
                    };
                    for part in parts {
                        drafts.push(DraftChunk {
                            start_block: block.block_index,
                            end_block: block.block_index,
                            section_path: block.section_path.clone(),
                            section_heading: block.section_heading.clone(),
                            content: part,
                            has_code_or_cli: btype == BlockType::CodeCli,
                            oversized_atomic_split: true,
                        });
                    }
                    continue;
                }

                // Atomic block <= max_atomic_chars stays 100% intact, never sliced by overlap.
                if cur_text.is_empty() {
                    cur_start_block = Some(block.block_index);
                    cur_section_path = block.section_path.clone();
                    cur_section_heading = block.section_heading.clone();
                } else {
                    cur_text.push_str("\n\n");
                    cur_chars += 2;
                }
                cur_text.push_str(trimmed);
                cur_chars += bchars;
                cur_end_block = block.block_index;
                cur_has_atomic = true;
                if btype == BlockType::CodeCli {
                    cur_has_code = true;
                }

                if cur_chars >= self.cfg.max_chars {
                    flush_current(
                        &mut drafts,
                        &mut cur_text,
                        &mut cur_chars,
                        &mut cur_start_block,
                        cur_end_block,
                        &cur_section_path,
                        &cur_section_heading,
                        &mut cur_has_code,
                        &mut cur_has_atomic,
                    );
                }
                continue;
            }

            // Non-atomic prose/heading block.
            if bchars > self.cfg.max_chars {
                let prev_overlap = if !cur_has_atomic && !cur_text.is_empty() {
                    let ov = tail_chars(&cur_text, self.cfg.overlap_chars);
                    flush_current(
                        &mut drafts,
                        &mut cur_text,
                        &mut cur_chars,
                        &mut cur_start_block,
                        cur_end_block,
                        &cur_section_path,
                        &cur_section_heading,
                        &mut cur_has_code,
                        &mut cur_has_atomic,
                    );
                    ov
                } else {
                    flush_current(
                        &mut drafts,
                        &mut cur_text,
                        &mut cur_chars,
                        &mut cur_start_block,
                        cur_end_block,
                        &cur_section_path,
                        &cur_section_heading,
                        &mut cur_has_code,
                        &mut cur_has_atomic,
                    );
                    String::new()
                };

                let combined = if prev_overlap.is_empty() {
                    trimmed.to_string()
                } else {
                    format!("{prev_overlap}\n\n{trimmed}")
                };
                for piece in
                    split_prose_by_chars(&combined, self.cfg.max_chars, self.cfg.overlap_chars)
                {
                    drafts.push(DraftChunk {
                        start_block: block.block_index,
                        end_block: block.block_index,
                        section_path: block.section_path.clone(),
                        section_heading: block.section_heading.clone(),
                        content: piece,
                        has_code_or_cli: false,
                        oversized_atomic_split: false,
                    });
                }
                continue;
            }

            let needed = if cur_text.is_empty() {
                bchars
            } else {
                bchars + 2
            };
            if !cur_text.is_empty() && cur_chars + needed > self.cfg.max_chars {
                let ov = if !cur_has_atomic {
                    tail_chars(&cur_text, self.cfg.overlap_chars)
                } else {
                    String::new()
                };
                flush_current(
                    &mut drafts,
                    &mut cur_text,
                    &mut cur_chars,
                    &mut cur_start_block,
                    cur_end_block,
                    &cur_section_path,
                    &cur_section_heading,
                    &mut cur_has_code,
                    &mut cur_has_atomic,
                );
                if !ov.is_empty() {
                    cur_text.push_str(&ov);
                    cur_chars = ov.chars().count();
                }
            }

            if cur_start_block.is_none() {
                cur_start_block = Some(block.block_index);
                cur_section_path = block.section_path.clone();
                cur_section_heading = block.section_heading.clone();
            }
            if !cur_text.is_empty() {
                cur_text.push_str("\n\n");
                cur_chars += 2;
            }
            cur_text.push_str(trimmed);
            cur_chars += bchars;
            cur_end_block = block.block_index;
        }

        flush_current(
            &mut drafts,
            &mut cur_text,
            &mut cur_chars,
            &mut cur_start_block,
            cur_end_block,
            &cur_section_path,
            &cur_section_heading,
            &mut cur_has_code,
            &mut cur_has_atomic,
        );

        // Handle image-only documents (e.g. 0-text scanned PDFs) so 0 assets are orphaned.
        if drafts.is_empty() && !assets.is_empty() {
            let first = &assets[0];
            let heading = if first.section_heading.is_empty() {
                metadata.source_filename.clone()
            } else {
                scrub_secrets(&first.section_heading)
            };
            let content = format!("[Image-backed SOP document: {heading}]");
            drafts.push(DraftChunk {
                start_block: 0,
                end_block: 0,
                section_path: first
                    .section_path
                    .iter()
                    .map(|s| scrub_secrets(s))
                    .collect(),
                section_heading: heading,
                content,
                has_code_or_cli: false,
                oversized_atomic_split: false,
            });
        }

        let mut linked_ids: Vec<Vec<String>> = vec![Vec::new(); drafts.len()];
        let mut linked_captions: Vec<Vec<String>> = vec![Vec::new(); drafts.len()];

        if !drafts.is_empty() {
            for asset in assets {
                let target_idx = drafts
                    .iter()
                    .position(|d| {
                        asset.block_index >= d.start_block && asset.block_index <= d.end_block
                    })
                    .or_else(|| {
                        if asset.block_index < drafts[0].start_block {
                            Some(0)
                        } else {
                            drafts
                                .iter()
                                .rposition(|d| d.end_block <= asset.block_index)
                                .or(Some(drafts.len() - 1))
                        }
                    })
                    .unwrap_or(0);

                linked_ids[target_idx].push(asset.asset_id.clone());
                linked_captions[target_idx].push(scrub_secrets(&asset.caption));
            }
        }

        drafts
            .into_iter()
            .enumerate()
            .map(|(chunk_index, d)| {
                let content_sha256 = sha256_text(&d.content);
                SopChunk {
                    chunk_id: format!(
                        "{}:v{}:{chunk_index}",
                        metadata.doc_id, metadata.doc_version
                    ),
                    chunk_index,
                    doc_id: metadata.doc_id.clone(),
                    source_filename: metadata.source_filename.clone(),
                    source_file_sha256: metadata.source_file_sha256.clone(),
                    segment: metadata.segment,
                    source_type: metadata.source_type,
                    doc_version: metadata.doc_version,
                    is_active: metadata.is_active,
                    valid_from: metadata.valid_from,
                    valid_until: metadata.valid_until,
                    role_acl: metadata.role_acl.clone(),
                    section_path: d.section_path.iter().map(|s| scrub_secrets(s)).collect(),
                    section_heading: scrub_secrets(&d.section_heading),
                    content: d.content,
                    has_code_or_cli: d.has_code_or_cli,
                    oversized_atomic_split: d.oversized_atomic_split,
                    asset_ids: std::mem::take(&mut linked_ids[chunk_index]),
                    asset_captions: std::mem::take(&mut linked_captions[chunk_index]),
                    content_sha256,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod slice2_chunker_tests {
    use super::*;

    #[test]
    fn split_table_repeats_markdown_header_on_continuation_chunks() {
        let mut table = String::from("| ColA | ColB |\n| --- | --- |");
        for i in 0..20 {
            table.push_str(&format!(
                "\n| Row{i}ValueLongText | Status{i}ValueLongText |"
            ));
        }
        let parts = split_table_by_newlines(&table, 180);
        assert!(parts.len() >= 2, "expected table split into multiple parts");
        for (idx, part) in parts.iter().enumerate() {
            assert!(
                part.starts_with("| ColA | ColB |\n| --- | --- |"),
                "part {idx} missing repeated header: {part}"
            );
        }
    }

    #[test]
    fn tail_chars_respects_word_boundary() {
        let text = "Langkah pertama buka Siebel Order Management lalu validasi status";
        let tail = tail_chars(text, 28);
        assert!(
            !tail.starts_with("ement"),
            "should not cut mid-word: {tail}"
        );
        assert!(tail.ends_with("validasi status"));
    }
}
