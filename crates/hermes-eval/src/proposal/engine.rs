//! Failure clustering, target allowlist, IPv4/IPv6 privacy detector, advisory disclaimer
//! checker, and deterministic skill proposal builder (spec §4.4, §2 H2/H4).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use regex::Regex;
use sop_core::{scrub_secrets, sha256_bytes, SopSegment};
use triage_engine::{
    parse_skill_frontmatter, skill_target_path_for_segment, validate_skill_target_path,
    EvalFindingRecord, FailureCategory, TriageError, TriageErrorCode, MAX_SKILL_BYTES,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalCluster {
    pub segment: SopSegment,
    pub failure_category: FailureCategory,
    pub count: usize,
    pub sample_reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedSkillChange {
    pub segment: SopSegment,
    pub target_path: String,
    pub branch_name: String,
    pub title: String,
    pub diff_summary: String,
    pub proposed_content: String,
    pub proposed_content_sha256: String,
}

fn branch_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^hermes/skill-(ebis|retail|wibs|general)-[0-9]{8}-[0-9a-f]{7,12}$")
            .unwrap_or_else(|_| unreachable!())
    })
}

fn ipv4_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"\b(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?:\.(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}\b",
        )
        .unwrap_or_else(|_| unreachable!())
    })
}

fn ipv6_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:[0-9a-f]{1,4}:){2,7}[0-9a-f]{1,4}\b")
            .unwrap_or_else(|_| unreachable!())
    })
}

/// Validates strict branch naming (`^hermes/skill-(ebis|retail|wibs|general)-[0-9]{8}-[0-9a-f]{7,12}$`).
pub fn validate_branch_name(branch: &str) -> Result<(), TriageError> {
    if !branch_regex().is_match(branch) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "branch_name must match ^hermes/skill-(ebis|retail|wibs|general)-YYYYMMDD-<hex>$",
        ));
    }
    Ok(())
}

/// Detects literal IPv4/IPv6 addresses outside the inert placeholder allowlist (`127.0.0.1`, `10.0.0.10`).
pub fn contains_forbidden_ip(text: &str) -> bool {
    for m in ipv4_regex().find_iter(text) {
        let ip = m.as_str();
        if ip != "127.0.0.1" && ip != "10.0.0.10" {
            return true;
        }
    }
    ipv6_regex().is_match(text)
}

/// Validates a proposed `skills/<segment>.md` content before writing to any Git branch.
pub fn validate_proposed_skill_content(
    target_path: &str,
    expected_segment: SopSegment,
    content: &str,
) -> Result<String, TriageError> {
    let target_seg = validate_skill_target_path(target_path)?;
    if target_seg != expected_segment {
        return Err(TriageError::new(
            TriageErrorCode::ProposalTargetForbidden,
            "target_path segment does not match expected segment",
        ));
    }
    if content.len() > MAX_SKILL_BYTES {
        return Err(TriageError::new(
            TriageErrorCode::PayloadTooLarge,
            "proposed skill content exceeds 32 KiB limit",
        ));
    }
    let scrubbed = scrub_secrets(content);
    if contains_forbidden_ip(&scrubbed) {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "proposed skill content contains a forbidden literal IP address",
        ));
    }
    let (fm, body) = parse_skill_frontmatter(&scrubbed)?;
    if fm.segment != expected_segment {
        return Err(TriageError::new(
            TriageErrorCode::ProposalTargetForbidden,
            "proposed skill frontmatter segment mismatch",
        ));
    }
    if body.contains("```") {
        let lower = body.to_ascii_lowercase();
        let has_advisory =
            lower.contains("manual") || lower.contains("advisory") || lower.contains("referensi");
        if !has_advisory {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "proposed skill code block must include an advisory/manual-execution disclaimer",
            ));
        }
    }
    Ok(scrubbed)
}

#[derive(Debug, Clone)]
pub struct SkillProposalEngine {
    min_cluster_size: usize,
}

impl SkillProposalEngine {
    pub fn new(min_cluster_size: usize) -> Result<Self, TriageError> {
        if min_cluster_size == 0 {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "min_cluster_size must be >= 1",
            ));
        }
        Ok(Self { min_cluster_size })
    }

    pub fn cluster_failures(&self, findings: &[EvalFindingRecord]) -> Vec<ProposalCluster> {
        let mut groups: BTreeMap<(String, FailureCategory), (SopSegment, Vec<String>)> =
            BTreeMap::new();
        for f in findings {
            let is_fail = f.faithfulness_score.is_some_and(|s| s < 0.95)
                || !f.discipline_ok
                || !f.advisory_only_ok;
            if !is_fail {
                continue;
            }
            let cat = f.failure_category.unwrap_or(FailureCategory::Other);
            let seg_key = match f.segment {
                SopSegment::Ebis => "ebis",
                SopSegment::Retail => "retail",
                SopSegment::Wibs => "wibs",
                SopSegment::General => "general",
            }
            .to_string();
            let entry = groups
                .entry((seg_key, cat))
                .or_insert_with(|| (f.segment, Vec::new()));
            entry.1.push(scrub_secrets(&f.reason));
        }

        groups
            .into_iter()
            .filter_map(|((_, cat), (seg, mut reasons))| {
                if reasons.len() < self.min_cluster_size {
                    return None;
                }
                let count = reasons.len();
                reasons.truncate(5);
                Some(ProposalCluster {
                    segment: seg,
                    failure_category: cat,
                    count,
                    sample_reasons: reasons,
                })
            })
            .collect()
    }

    /// Builds a validated, scrubbed proposal appending a concise remediation guideline
    /// to the existing segment skill file.
    pub fn build_proposal(
        &self,
        cluster: &ProposalCluster,
        existing_skill_markdown: &str,
        now: DateTime<Utc>,
    ) -> Result<ProposedSkillChange, TriageError> {
        let target_path = skill_target_path_for_segment(cluster.segment).to_string();
        let (fm, body) = parse_skill_frontmatter(existing_skill_markdown)?;
        if fm.segment != cluster.segment {
            return Err(TriageError::new(
                TriageErrorCode::ProposalTargetForbidden,
                "existing skill frontmatter segment does not match cluster segment",
            ));
        }
        let next_version = fm.version.saturating_add(1);
        let date_iso = now.format("%Y-%m-%d").to_string();
        let date_compact = now.format("%Y%m%d").to_string();
        let seg_str = match cluster.segment {
            SopSegment::Ebis => "EBIS",
            SopSegment::Retail => "RETAIL",
            SopSegment::Wibs => "WIBS",
            SopSegment::General => "GENERAL",
        };
        let seg_lower = seg_str.to_ascii_lowercase();
        let note_line = match cluster.failure_category {
            FailureCategory::CitationGap => {
                "Wajib sertakan sitasi nama dokumen dan versi aktif SOP pada setiap rekomendasi teknis."
            }
            FailureCategory::Hallucination => {
                "Jika langkah tidak tercantum di SOP aktif, laporkan sebagai NO SOP MATCH tanpa mengarang prosedur."
            }
            FailureCategory::PrematureVerdict => {
                "Pastikan konfirmasi eksplisit pengguna pada tahap CONFIRM sebelum mengeluarkan VERDICT."
            }
            FailureCategory::FormattingLoss => {
                "Pertahankan seluruh blok perintah CLI/SQL secara verbatim dan sertakan catatan eksekusi manual (advisory)."
            }
            FailureCategory::RefusalFalsePositive => {
                "Bedakan permintaan referensi query (izinkan sebagai panduan manual advisory) dari permintaan eksekusi langsung ke DB."
            }
            FailureCategory::Other => {
                "Periksa ulang kelengkapan slot gejala, komponen, dan disclaimer advisory sebelum menyusun jawaban akhir."
            }
        };

        let proposed_raw = format!(
            "---\nsegment: {seg_str}\nversion: {next_version}\nupdated_at: {date_iso}\n---\n\n{body}\n\n## Pembaruan Hermes Loop 2 ({date_iso})\n- Pola temuan: `{}` ({} kasus). {note_line}\n",
            cluster.failure_category.as_str(),
            cluster.count,
        );
        let proposed_content =
            validate_proposed_skill_content(&target_path, cluster.segment, &proposed_raw)?;
        let digest = sha256_bytes(proposed_content.as_bytes());
        let short_sha = &digest[..8];
        let branch_name = format!("hermes/skill-{seg_lower}-{date_compact}-{short_sha}");
        validate_branch_name(&branch_name)?;

        let title = format!(
            "chore(skills): tighten {seg_str} playbook for {} (v{next_version})",
            cluster.failure_category.as_str()
        );
        let diff_summary = scrub_secrets(&format!(
            "Cluster {} ({} findings) on {}: {}",
            cluster.failure_category.as_str(),
            cluster.count,
            target_path,
            note_line
        ));

        Ok(ProposedSkillChange {
            segment: cluster.segment,
            target_path,
            branch_name,
            title,
            diff_summary,
            proposed_content,
            proposed_content_sha256: digest,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use triage_engine::SampleBucket;
    use uuid::Uuid;

    fn mk_finding(seg: SopSegment, cat: FailureCategory, score: f32) -> EvalFindingRecord {
        EvalFindingRecord {
            finding_id: Uuid::new_v4(),
            run_id: Uuid::new_v4(),
            session_id: Uuid::new_v4(),
            evaluator_version: "v1".to_string(),
            segment: seg,
            sample_bucket: SampleBucket::Fail,
            judge_provider: "local".to_string(),
            judge_fallback: false,
            faithfulness_score: Some(score),
            discipline_ok: true,
            advisory_only_ok: true,
            failure_category: Some(cat),
            reason: "missing verbatim snippet".to_string(),
            created_at: Utc::now(),
        }
    }

    #[test]
    fn engine_clusters_and_builds_valid_proposal_and_blocks_ips() {
        let engine = SkillProposalEngine::new(2).expect("engine");
        let findings = vec![
            mk_finding(SopSegment::Ebis, FailureCategory::CitationGap, 0.5),
            mk_finding(SopSegment::Ebis, FailureCategory::CitationGap, 0.6),
            mk_finding(SopSegment::Retail, FailureCategory::Hallucination, 0.4),
        ];
        let clusters = engine.cluster_failures(&findings);
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0].segment, SopSegment::Ebis);
        assert_eq!(clusters[0].count, 2);

        let base_skill =
            "---\nsegment: EBIS\nversion: 1\nupdated_at: 2026-12-04\n---\n\n# EBIS\nPanduan.\n";
        let change = engine
            .build_proposal(&clusters[0], base_skill, Utc::now())
            .expect("proposal");
        assert_eq!(change.target_path, "skills/ebis.md");
        assert!(change.branch_name.starts_with("hermes/skill-ebis-"));
        assert!(change.proposed_content.contains("version: 2"));

        // Literal IP must be rejected
        assert!(contains_forbidden_ip("connect to 192.168.10.22"));
        assert!(!contains_forbidden_ip("synthetic 10.0.0.10 and 127.0.0.1"));
        let bad_ip =
            "---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-04\n---\nServer 10.20.30.40\n";
        assert!(
            validate_proposed_skill_content("skills/ebis.md", SopSegment::Ebis, bad_ip).is_err()
        );

        // Code block without advisory disclaimer must be rejected
        let no_adv = "---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-04\n---\n```sql\nSELECT 1 FROM DUAL;\n```\n";
        assert!(
            validate_proposed_skill_content("skills/ebis.md", SopSegment::Ebis, no_adv).is_err()
        );

        // soul.md target forbidden
        assert_eq!(
            validate_proposed_skill_content("soul.md", SopSegment::Ebis, base_skill)
                .expect_err("soul.md")
                .code,
            TriageErrorCode::ProposalTargetForbidden
        );
    }
}
