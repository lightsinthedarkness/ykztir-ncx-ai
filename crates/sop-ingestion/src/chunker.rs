use sop_core::{
    scrub_secrets, sha256_text, BlockType, ExtractedAsset, ParsedBlock, ParsedDocument, SopChunk,
    SopMetadata, UnicodeScalarSpan,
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
            "sqlplus",
            "tnsping",
            "lsnrctl",
            "openssl ",
            "ps -ef",
            "grep ",
            "tail ",
            "export ",
            "curl ",
            "sudo ",
            "#!/",
            "select ",
            "with ",
            "begin",
            "exec ",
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

/// Extracts whole trailing lines fitting within `max_chars` Unicode scalars so post-atomic
/// overlap preserves prerequisite/tail lines without slicing CLI commands or table rows mid-line.
fn tail_lines_within(text: &str, max_chars: usize) -> String {
    if max_chars == 0 || text.trim().is_empty() {
        return String::new();
    }
    let mut picked: Vec<&str> = Vec::new();
    let mut total = 0usize;
    for line in text.lines().rev() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let len = t.chars().count();
        let added = if picked.is_empty() { len } else { len + 1 };
        if total + added > max_chars {
            if picked.is_empty() {
                // Single trailing line exceeds max_chars: fall back to clean char tail.
                return tail_chars(t, max_chars);
            }
            break;
        }
        picked.push(t);
        total += added;
    }
    picked.reverse();
    picked.join("\n")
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
        let mut cur_is_heading_only = false;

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
                // Flush prose before an atomic block if combining would exceed max_chars,
                // EXCEPT when the accumulator only holds a heading and heading + atomic fits
                // within `max_atomic_chars` (prevents orphan heading-only chunks — F1-04).
                let needed = if cur_text.is_empty() {
                    bchars
                } else {
                    bchars + 2
                };
                let keep_heading_attached =
                    cur_is_heading_only && cur_chars + needed <= self.cfg.max_atomic_chars;

                // M1: When the accumulator holds only a heading and heading + atomic exceeds
                // `max_atomic_chars`, retain the heading on the first bounded split chunk instead
                // of flushing an orphan heading-only chunk.
                if cur_is_heading_only && cur_chars + needed > self.cfg.max_atomic_chars {
                    let heading_prefix = cur_text.trim().to_string();
                    let heading_start = cur_start_block.unwrap_or(block.block_index);
                    cur_text.clear();
                    cur_chars = 0;
                    cur_start_block = None;
                    cur_has_code = false;
                    cur_has_atomic = false;
                    cur_is_heading_only = false;

                    let combined_atomic = format!("{heading_prefix}\n\n{trimmed}");
                    let parts = if btype == BlockType::Table {
                        split_table_by_newlines(&combined_atomic, self.cfg.max_atomic_chars)
                    } else {
                        split_atomic_by_newlines(&combined_atomic, self.cfg.max_atomic_chars)
                    };
                    for (idx, part) in parts.into_iter().enumerate() {
                        drafts.push(DraftChunk {
                            start_block: if idx == 0 {
                                heading_start
                            } else {
                                block.block_index
                            },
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

                if !cur_text.is_empty()
                    && cur_chars + needed > self.cfg.max_chars
                    && !keep_heading_attached
                {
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
                cur_is_heading_only = false;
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
                let prev_overlap = if !cur_text.is_empty() {
                    let ov = if cur_has_atomic {
                        tail_lines_within(&cur_text, self.cfg.overlap_chars)
                    } else {
                        tail_chars(&cur_text, self.cfg.overlap_chars)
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
                    ov
                } else {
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
                let ov = if cur_has_atomic {
                    tail_lines_within(&cur_text, self.cfg.overlap_chars)
                } else {
                    tail_chars(&cur_text, self.cfg.overlap_chars)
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
                cur_is_heading_only = btype == BlockType::Heading;
            } else if btype != BlockType::Heading {
                cur_is_heading_only = false;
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
            let content = sop_core::format_image_only_placeholder(&heading);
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
                // H10: Only Approved asset captions may enter chunk captions / lexical index;
                // PendingReview and Rejected captions stay empty until approved & reindexed.
                if asset.review_status == sop_core::AssetReviewStatus::Approved {
                    linked_captions[target_idx].push(scrub_secrets(&asset.caption));
                } else {
                    linked_captions[target_idx].push(String::new());
                }
            }
        }

        // M1: Map each chunk's `source_span` against the canonical normalized source text built
        // from parsed blocks (preserving `\n\n` separators and never double-counting overlap).
        // Emit `None` when a chunk cannot be reproduced verbatim as a contiguous slice.
        let canonical_source: String = doc
            .blocks
            .iter()
            .map(|b| scrub_secrets(b.text.trim()))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let total_source_chars = canonical_source.chars().count();
        let mut search_from_byte = 0usize;
        drafts
            .into_iter()
            .enumerate()
            .map(|(chunk_index, d)| {
                let content_sha256 = sha256_text(&d.content);
                let source_span = if d.content.is_empty() || canonical_source.is_empty() {
                    None
                } else {
                    let found_byte = canonical_source[search_from_byte..]
                        .find(&d.content)
                        .map(|rel| search_from_byte + rel);
                    found_byte.and_then(|start_byte| {
                        let start_char = canonical_source[..start_byte].chars().count();
                        let len_chars = d.content.chars().count();
                        let end_char = start_char.saturating_add(len_chars);
                        // Advance search cursor by at least 1 char so repeated headers map to
                        // their subsequent occurrence rather than re-matching the first one.
                        search_from_byte = canonical_source[start_byte..]
                            .chars()
                            .next()
                            .map(|ch| start_byte + ch.len_utf8())
                            .unwrap_or(canonical_source.len());
                        UnicodeScalarSpan::new(start_char, end_char, total_source_chars)
                    })
                };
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
                    source_span,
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

    #[test]
    fn h10_and_m1_post_atomic_overlap_source_span_roundtrip_and_pending_caption_gate() {
        use sop_core::{
            AssetReviewStatus, CaptionStatus, ExtractedAsset, SopMetadata, SopSegment, SourceType,
        };
        use std::num::NonZeroU32;

        let meta = SopMetadata {
            doc_id: "ebis-chunk-test".to_string(),
            source_filename: "sop.md".to_string(),
            source_file_sha256: "a".repeat(64),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            doc_version: NonZeroU32::new(1).expect("nz"),
            is_active: true,
            valid_from: chrono::Utc::now(),
            valid_until: None,
            role_acl: vec!["user_kantor".to_string()],
        };
        let blocks = vec![
            ParsedBlock {
                block_index: 0,
                block_type: BlockType::CodeCli,
                section_path: vec!["Prosedur".to_string()],
                section_heading: "Prosedur".to_string(),
                text: "```bash\nkeytool -list -keystore ks.jks\n# PRASYARAT_WAJIB_CAB_TAIL\n```"
                    .to_string(),
            },
            ParsedBlock {
                block_index: 1,
                block_type: BlockType::Paragraph,
                section_path: vec!["Prosedur".to_string()],
                section_heading: "Prosedur".to_string(),
                text: "🔐 ".to_string()
                    + &"Langkah verifikasi lanjutan pasca perintah. ".repeat(12),
            },
        ];
        let assets = vec![
            ExtractedAsset {
                asset_id: "a-pending".to_string(),
                doc_id: meta.doc_id.clone(),
                doc_version: meta.doc_version,
                filename: "pending.png".to_string(),
                mime_type: "image/png".to_string(),
                storage_uri: "assets/pending.png".to_string(),
                caption: "PENDING_UNIQUE_ORA_99999".to_string(),
                caption_status: CaptionStatus::Ok,
                review_status: AssetReviewStatus::PendingReview,
                section_path: vec!["Prosedur".to_string()],
                section_heading: "Prosedur".to_string(),
                block_index: 0,
                order_index: 0,
            },
            ExtractedAsset {
                asset_id: "a-approved".to_string(),
                doc_id: meta.doc_id.clone(),
                doc_version: meta.doc_version,
                filename: "approved.png".to_string(),
                mime_type: "image/png".to_string(),
                storage_uri: "assets/approved.png".to_string(),
                caption: "APPROVED_UNIQUE_CAPTION".to_string(),
                caption_status: CaptionStatus::Ok,
                review_status: AssetReviewStatus::Approved,
                section_path: vec!["Prosedur".to_string()],
                section_heading: "Prosedur".to_string(),
                block_index: 0,
                order_index: 1,
            },
        ];
        let chunker = CommandSafeChunker::new(ChunkerConfig {
            max_chars: 180,
            overlap_chars: 60,
            max_atomic_chars: 4_800,
        });
        let doc = ParsedDocument {
            source_filename: meta.source_filename.clone(),
            source_file_sha256: meta.source_file_sha256.clone(),
            blocks: blocks.clone(),
            images: vec![],
        };
        let chunks = chunker.chunk_document(&meta, &doc, &assets);
        assert!(
            chunks.len() >= 2,
            "expected multiple chunks, got {}",
            chunks.len()
        );

        // H10: PendingReview caption MUST be blank; Approved caption MUST be preserved.
        assert_eq!(chunks[0].asset_captions[0], "");
        assert_eq!(chunks[0].asset_captions[1], "APPROVED_UNIQUE_CAPTION");

        // H10 (post-atomic overlap): prerequisite tail from atomic block carried into chunk 1.
        assert!(
            chunks[1].content.contains("PRASYARAT_WAJIB_CAB_TAIL"),
            "post-atomic overlap missing tail prerequisite: {}",
            chunks[1].content
        );

        // M1: source_span reproduces chunk 0 verbatim via Unicode scalar slice over canonical source!
        let canonical_source: String = doc
            .blocks
            .iter()
            .map(|b| b.text.trim())
            .collect::<Vec<_>>()
            .join("\n\n");
        let span0 = chunks[0].source_span.expect("chunk 0 span");
        let sliced0: String = canonical_source
            .chars()
            .skip(span0.start_char)
            .take(span0.visible_chars())
            .collect();
        assert_eq!(sliced0, chunks[0].content);

        // M1: exact 4,800 vs 4,801 heading retention boundary.
        let heading = "Heading Pendek"; // 14 chars
        let exact_atomic = format!("```\n{}\n```", "x".repeat(4_800 - 14 - 2 - 8));
        assert_eq!(
            heading.chars().count() + 2 + exact_atomic.chars().count(),
            4_800
        );
        let over_atomic = format!("```\n{}\n```", "x".repeat(4_801 - 14 - 2 - 8));
        assert_eq!(
            heading.chars().count() + 2 + over_atomic.chars().count(),
            4_801
        );
        let default_chunker = CommandSafeChunker::new(ChunkerConfig::default());
        let fit_doc = ParsedDocument {
            source_filename: meta.source_filename.clone(),
            source_file_sha256: meta.source_file_sha256.clone(),
            blocks: vec![
                ParsedBlock {
                    block_index: 0,
                    block_type: BlockType::Heading,
                    section_path: vec![heading.to_string()],
                    section_heading: heading.to_string(),
                    text: heading.to_string(),
                },
                ParsedBlock {
                    block_index: 1,
                    block_type: BlockType::CodeCli,
                    section_path: vec![heading.to_string()],
                    section_heading: heading.to_string(),
                    text: exact_atomic,
                },
            ],
            images: vec![],
        };
        let fit_chunks = default_chunker.chunk_document(&meta, &fit_doc, &[]);
        assert_eq!(
            fit_chunks.len(),
            1,
            "exact 4,800 must keep heading attached"
        );

        let over_doc = ParsedDocument {
            source_filename: meta.source_filename.clone(),
            source_file_sha256: meta.source_file_sha256.clone(),
            blocks: vec![
                ParsedBlock {
                    block_index: 0,
                    block_type: BlockType::Heading,
                    section_path: vec![heading.to_string()],
                    section_heading: heading.to_string(),
                    text: heading.to_string(),
                },
                ParsedBlock {
                    block_index: 1,
                    block_type: BlockType::CodeCli,
                    section_path: vec![heading.to_string()],
                    section_heading: heading.to_string(),
                    text: over_atomic,
                },
            ],
            images: vec![],
        };
        let over_chunks = default_chunker.chunk_document(&meta, &over_doc, &[]);
        assert_eq!(
            over_chunks.len(),
            2,
            "4,801 must bounded-split into 2 chunks"
        );
        assert!(
            over_chunks[0].content.starts_with(heading)
                && over_chunks[0].content.chars().count() <= 4_800
                && over_chunks[0].content.chars().count() > heading.chars().count() + 2,
            "4,801 must retain heading attached to bounded atomic prefix (no orphan heading): len={}",
            over_chunks[0].content.chars().count()
        );
        assert!(
            over_chunks[0].oversized_atomic_split && over_chunks[1].oversized_atomic_split,
            "bounded split chunks must set oversized_atomic_split"
        );
    }

    #[test]
    fn m1_source_span_tracks_second_overlap_and_repeated_headers_without_backward_remap() {
        use sop_core::{SopMetadata, SopSegment, SourceType};
        use std::num::NonZeroU32;

        let meta = SopMetadata {
            doc_id: "ebis-span-test".to_string(),
            source_filename: "sop.md".to_string(),
            source_file_sha256: "b".repeat(64),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            doc_version: NonZeroU32::new(1).expect("nz"),
            is_active: true,
            valid_from: chrono::Utc::now(),
            valid_until: None,
            role_acl: vec!["user_kantor".to_string()],
        };
        let repeated_header = "Prosedur Verifikasi";
        let doc = ParsedDocument {
            source_filename: meta.source_filename.clone(),
            source_file_sha256: meta.source_file_sha256.clone(),
            blocks: vec![
                ParsedBlock {
                    block_index: 0,
                    block_type: BlockType::Heading,
                    section_path: vec![repeated_header.to_string()],
                    section_heading: repeated_header.to_string(),
                    text: repeated_header.to_string(),
                },
                ParsedBlock {
                    block_index: 1,
                    block_type: BlockType::Paragraph,
                    section_path: vec![repeated_header.to_string()],
                    section_heading: repeated_header.to_string(),
                    text: "🔐 Bagian satu: periksa koneksi gateway Siebel dan pastikan log bersih."
                        .to_string(),
                },
                ParsedBlock {
                    block_index: 2,
                    block_type: BlockType::Paragraph,
                    section_path: vec![repeated_header.to_string()],
                    section_heading: repeated_header.to_string(),
                    text: "Bagian dua: jalankan validasi layanan order management setelah jeda."
                        .to_string(),
                },
                ParsedBlock {
                    block_index: 3,
                    block_type: BlockType::Heading,
                    section_path: vec![repeated_header.to_string()],
                    section_heading: repeated_header.to_string(),
                    text: repeated_header.to_string(),
                },
                ParsedBlock {
                    block_index: 4,
                    block_type: BlockType::Paragraph,
                    section_path: vec![repeated_header.to_string()],
                    section_heading: repeated_header.to_string(),
                    text: "Bagian tiga: konfirmasi status akhir dan simpan tiket insiden."
                        .to_string(),
                },
            ],
            images: vec![],
        };
        let chunker = CommandSafeChunker::new(ChunkerConfig {
            max_chars: 110,
            overlap_chars: 30,
            max_atomic_chars: 4_800,
        });
        let chunks = chunker.chunk_document(&meta, &doc, &[]);
        assert!(
            chunks.len() >= 3,
            "expected >=3 chunks, got {}",
            chunks.len()
        );

        let canonical_source: String = doc
            .blocks
            .iter()
            .map(|b| b.text.trim())
            .collect::<Vec<_>>()
            .join("\n\n");

        let mut prev_start: Option<usize> = None;
        for chunk in &chunks {
            if let Some(span) = chunk.source_span {
                let sliced: String = canonical_source
                    .chars()
                    .skip(span.start_char)
                    .take(span.visible_chars())
                    .collect();
                assert_eq!(sliced, chunk.content, "span must reproduce chunk verbatim");
                if let Some(prev) = prev_start {
                    assert!(
                        span.start_char > prev,
                        "source_span must advance monotonically without backward remap: {} <= {}",
                        span.start_char,
                        prev
                    );
                }
                prev_start = Some(span.start_char);
            }
        }
        // The last chunk contains the second repeated header; verify its span starts after chunk 0!
        let last = chunks.last().expect("last chunk");
        assert!(last.content.contains(repeated_header));
        let last_span = last.source_span.expect("repeated header chunk span");
        let first_span = chunks[0].source_span.expect("first chunk span");
        assert!(
            last_span.start_char > first_span.end_char,
            "repeated header must map to second occurrence ({} > {})",
            last_span.start_char,
            first_span.end_char
        );
    }
}
