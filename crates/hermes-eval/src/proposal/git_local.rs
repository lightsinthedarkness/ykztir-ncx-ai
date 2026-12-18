//! Offline-first `LocalBranchPrSink` (spec §4.4, §2 H3, Gate G1 v2 minor note #3):
//! - Uses an isolated temporary worktree (`git worktree add -b <branch> -- <wt> <base_ref>`)
//!   inside `tempfile::TempDir` with guaranteed RAII `git worktree remove --force`.
//! - Never modifies the live working tree, index, or `main`/`master`.
//! - Disables git hooks via a portable empty directory inside `TempDir`, sets
//!   `GIT_TERMINAL_PROMPT=0` and `GIT_CONFIG_NOSYSTEM=1`, uses `Command::new("git")` (0 shell),
//!   and verifies non-symlink target inside the worktree before writing.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use triage_engine::{
    db::repositories::hermes::{ProposalClaim, SubmissionOutcome},
    SqlxHermesRepository,
};
use triage_engine::{TriageError, TriageErrorCode};
use uuid::Uuid;

use crate::proposal::engine::{
    regression_proposal_path_for_branch, validate_branch_name, validate_proposed_skill_content,
    validate_regression_case_yaml,
};
use crate::proposal::{GitPrSink, PrSubmission, ProposalSubmission};

#[derive(Debug, Clone)]
pub struct LocalBranchPrSink {
    repo_root: PathBuf,
    base_ref: String,
}

impl LocalBranchPrSink {
    pub fn new(repo_root: PathBuf, base_ref: impl Into<String>) -> Result<Self, TriageError> {
        if !repo_root.is_absolute() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "LocalBranchPrSink repo_root must be an absolute path",
            ));
        }
        let base_ref = base_ref.into();
        if base_ref.trim().is_empty()
            || base_ref.starts_with('-')
            || base_ref.contains("..")
            || base_ref.chars().any(char::is_whitespace)
        {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "invalid base_ref for LocalBranchPrSink",
            ));
        }
        Ok(Self {
            repo_root,
            base_ref,
        })
    }
}

fn run_git(repo_dir: &Path, hooks_dir: &Path, args: &[&str]) -> Result<String, TriageError> {
    let bytes = git_bytes(repo_dir, hooks_dir, args)?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}
fn git_bytes(repo_dir: &Path, hooks_dir: &Path, args: &[&str]) -> Result<Vec<u8>, TriageError> {
    let hooks_cfg = format!("core.hooksPath={}", hooks_dir.display());
    let output = Command::new("git")
        .current_dir(repo_dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .arg("-c")
        .arg(&hooks_cfg)
        .args(args)
        .output()
        .map_err(|err| {
            TriageError::new(
                TriageErrorCode::Internal,
                format!("failed to spawn git: {err}"),
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(TriageError::new(
            TriageErrorCode::ProposalReviewConflict,
            format!(
                "git {:?} failed: {}",
                args.first().unwrap_or(&""),
                stderr.trim()
            ),
        ));
    }
    Ok(output.stdout)
}

struct WorktreeGuard {
    repo_root: PathBuf,
    hooks_dir: PathBuf,
    wt_dir: PathBuf,
    cleanup: Option<(SqlxHermesRepository, ProposalClaim)>,
    committed: bool,
    moved: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for WorktreeGuard {
    fn drop(&mut self) {
        let wt_str = self.wt_dir.to_string_lossy().to_string();
        let _ = run_git(
            &self.repo_root,
            &self.hooks_dir,
            &["worktree", "remove", "--force", "--", &wt_str],
        );
        if !self.committed {
            if let Some((repo, claim)) = &self.cleanup {
                if let Some(a) = &claim.artifact {
                    let result = tokio::runtime::Handle::current().block_on(delete_owned(
                        repo,
                        claim,
                        &self.repo_root,
                        &self.hooks_dir,
                        &a.base_commit_sha,
                    ));
                    if matches!(result, Ok(false)) {
                        self.moved.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                }
            }
        }
    }
}

fn write_worktree_file_no_symlinks(
    wt_dir: &Path,
    rel_path: &str,
    bytes: &[u8],
) -> Result<(), TriageError> {
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
    for comp in Path::new(rel_path).components() {
        match comp {
            Component::Normal(seg) => parts.push(seg),
            _ => {
                return Err(TriageError::new(
                    TriageErrorCode::ProposalTargetForbidden,
                    "refusing non-relative or parent-traversing proposal target path",
                ));
            }
        }
    }
    let Some((file_name, parent_parts)) = parts.split_last() else {
        return Err(TriageError::new(
            TriageErrorCode::ProposalTargetForbidden,
            "empty proposal target path",
        ));
    };

    let mut curr = wt_dir.to_path_buf();
    for seg in parent_parts {
        curr.push(seg);
        match fs::symlink_metadata(&curr) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(TriageError::new(
                        TriageErrorCode::ProposalTargetForbidden,
                        "refusing to write under symlinked or non-directory path in worktree",
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&curr).map_err(|create_err| {
                    TriageError::new(
                        TriageErrorCode::Internal,
                        format!("failed to create proposal directory in worktree: {create_err}"),
                    )
                })?;
            }
            Err(err) => {
                return Err(TriageError::new(
                    TriageErrorCode::Internal,
                    format!("failed to stat parent directory in worktree: {err}"),
                ));
            }
        }
    }

    let file_path = curr.join(file_name);
    // Use symlink_metadata directly (never .exists()) so dangling symlinks cannot bypass.
    match fs::symlink_metadata(&file_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(TriageError::new(
                    TriageErrorCode::ProposalTargetForbidden,
                    "refusing to write to symlinked proposal target in worktree",
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(TriageError::new(
                TriageErrorCode::Internal,
                format!("failed to stat target in worktree: {err}"),
            ));
        }
    }
    fs::write(&file_path, bytes).map_err(|err| {
        TriageError::new(
            TriageErrorCode::Internal,
            format!("failed to write proposal file in worktree: {err}"),
        )
    })
}

const FOREIGN: &str = "FOREIGN_OR_AMBIGUOUS_GIT_REF";
const LEGACY: &str = "LEGACY_UNVERIFIABLE_NEEDS_REVIEW";
const MOVED: &str = "GIT_REF_MOVED_DURING_CLEANUP";
fn conflict(code: &'static str) -> TriageError {
    TriageError::new(TriageErrorCode::ProposalReviewConflict, code)
}
fn compare_delete(root: &Path, hooks: &Path, branch: &str, base: &str) -> bool {
    run_git(
        root,
        hooks,
        &["update-ref", "-d", &format!("refs/heads/{branch}"), base],
    )
    .is_ok()
}
async fn delete_owned(
    repo: &SqlxHermesRepository,
    c: &ProposalClaim,
    root: &Path,
    hooks: &Path,
    base: &str,
) -> Result<bool, TriageError> {
    let Some(proof) = &c.creation else {
        return Err(conflict(FOREIGN));
    };
    // Hold the PG fence through compare-and-delete and consumption of the token.
    let tx = repo.lock_creation(c, proof.token, base, Utc::now()).await?;
    let deleted = compare_delete(root, hooks, &c.proposal.branch_name, base);
    tx.commit()
        .await
        .map_err(|_| conflict("GIT_CLEANUP_ACK_FAILED"))?;
    Ok(deleted)
}
fn clean_worktree(root: &Path, hooks: &Path, c: &ProposalClaim) -> Result<(), TriageError> {
    if let (Some(proof), Some(a)) = (&c.creation, &c.artifact) {
        let wt = Path::new(&proof.path);
        if wt.exists() {
            let marker = wt.join(".hermes-reservation.json");
            let temp = std::env::temp_dir()
                .canonicalize()
                .map_err(|_| conflict(FOREIGN))?;
            let resolved = wt.canonicalize().map_err(|_| conflict(FOREIGN))?;
            if !wt.starts_with(std::env::temp_dir())
                || wt
                    .components()
                    .any(|part| part == std::path::Component::ParentDir)
                || !resolved.starts_with(&temp)
                || resolved == temp
                || resolved.file_name() != Some(std::ffi::OsStr::new("wt"))
                || wt.file_name() != Some(std::ffi::OsStr::new("wt"))
                || wt.is_symlink()
                || marker.is_symlink()
            {
                return Err(conflict(FOREIGN));
            }
            let data: serde_json::Value = fs::read(marker)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .ok_or_else(|| conflict(FOREIGN))?;
            if data["creation_token"] != proof.token.to_string()
                || data["proposal_id"] != c.proposal.proposal_id.to_string()
                || data["branch_name"] != c.proposal.branch_name
                || data["base_commit_sha"] != a.base_commit_sha
                || data["artifact_sha256"] != a.artifact_sha256
                || proof.oid != a.base_commit_sha
            {
                return Err(conflict(FOREIGN));
            }
            run_git(
                root,
                hooks,
                &["worktree", "remove", "--force", "--", &proof.path],
            )?;
        }
    }
    run_git(root, hooks, &["worktree", "prune"])?;
    Ok(())
}

fn verified_tip(
    root: &Path,
    hooks: &Path,
    c: &ProposalClaim,
    tip: &str,
    base: &str,
) -> Result<bool, TriageError> {
    let p = &c.proposal;
    if run_git(root, hooks, &["show", "-s", "--format=%P", tip])? != base {
        return Ok(false);
    }
    let mut expected = vec![p.target_path.as_str()];
    if let Some(path) = c
        .artifact
        .as_ref()
        .and_then(|a| a.regression_case_path.as_deref())
    {
        expected.push(path);
    }
    expected.sort_unstable();
    let diff = git_bytes(
        root,
        hooks,
        &["diff", "--no-renames", "--name-only", "-z", base, tip, "--"],
    )?;
    if diff != format!("{}\0", expected.join("\0")).as_bytes() {
        return Ok(false);
    }
    let read = |path: &str| git_bytes(root, hooks, &["cat-file", "blob", &format!("{tip}:{path}")]);
    let target = read(&p.target_path)?;
    if format!("{:x}", Sha256::digest(&target)) != p.proposed_content_sha256 {
        return Ok(false);
    }
    if let Some(a) = &c.artifact {
        if a.target_content_sha256 != p.proposed_content_sha256 {
            return Ok(false);
        }
        if let Some(path) = &a.regression_case_path {
            if Some(format!("{:x}", Sha256::digest(read(path)?))) != a.regression_content_sha256 {
                return Ok(false);
            }
        }
        let trailers = run_git(
            root,
            hooks,
            &["show", "-s", "--format=%(trailers:only,unfold)", tip],
        )?;
        let expected = ProposalSubmission::from_claim(c)?.markers();
        return Ok(expected
            .lines()
            .all(|marker| trailers.lines().filter(|line| *line == marker).count() == 1)
            && trailers
                .lines()
                .filter(|line| {
                    line.starts_with("Hermes-Proposal-Id:")
                        || line.starts_with("Hermes-Artifact-Sha256:")
                })
                .count()
                == 2);
    }
    // 0016 recorded the summary, not the title. Reconstruct the exact old
    // subject from its category and the proposed skill's version.
    let Some(category) = p
        .diff_summary
        .strip_prefix("Cluster ")
        .and_then(|s| s.split_whitespace().next())
    else {
        return Ok(false);
    };
    let (fm, _) = triage_engine::parse_skill_frontmatter(
        std::str::from_utf8(&target).map_err(|_| conflict(LEGACY))?,
    )?;
    let seg = triage_engine::db::repositories::segment_to_str(p.segment);
    let title = format!(
        "chore(skills): tighten {seg} playbook for {category} (v{})",
        fm.version
    );
    let meta = run_git(root, hooks, &["show", "-s", "--format=%an%n%ae%n%B", tip])?;
    Ok(fm.segment == p.segment
        && p.branch_name
            .starts_with(&format!("hermes/skill-{}-", seg.to_ascii_lowercase()))
        && meta
            == format!(
                "hermes-eval\nhermes-eval@local.invalid\n{title}\n\n{}",
                p.diff_summary.trim_end()
            ))
}

#[async_trait::async_trait]
impl GitPrSink for LocalBranchPrSink {
    async fn reservation_base(&self) -> Result<Option<String>, TriageError> {
        let tmp = TempDir::new().map_err(|_| conflict("GIT_TEMP_DIR"))?;
        run_git(
            &self.repo_root,
            tmp.path(),
            &[
                "rev-parse",
                "--verify",
                &format!("{}^{{commit}}", self.base_ref),
            ],
        )
        .map(Some)
    }
    async fn deliver(
        &self,
        repo: &SqlxHermesRepository,
        c: &ProposalClaim,
    ) -> Result<SubmissionOutcome, TriageError> {
        let fail = if c.artifact.is_some() {
            FOREIGN
        } else {
            LEGACY
        };
        if validate_branch_name(&c.proposal.branch_name).is_err() {
            return Ok(SubmissionOutcome::Failed(fail));
        }
        let tmp = TempDir::new().map_err(|_| conflict("GIT_TEMP_DIR"))?;
        let hooks = tmp.path();
        let root = &self.repo_root;
        let base = match &c.artifact {
            Some(a) => a.base_commit_sha.clone(),
            None => match self.reservation_base().await {
                Ok(Some(base)) => base,
                _ => return Ok(SubmissionOutcome::Failed(LEGACY)),
            },
        };
        if clean_worktree(root, hooks, c).is_err() {
            return Ok(SubmissionOutcome::Failed(fail));
        }
        let branch_ref = format!("refs/heads/{}", c.proposal.branch_name);
        let tip = run_git(
            root,
            hooks,
            &["for-each-ref", "--format=%(objectname)", &branch_ref],
        )?;
        if !tip.is_empty() {
            if tip != base {
                return Ok(
                    if verified_tip(root, hooks, c, &tip, &base).unwrap_or(false) {
                        SubmissionOutcome::Submitted(None, Some(tip))
                    } else {
                        SubmissionOutcome::Failed(fail)
                    },
                );
            }
            if c.artifact.is_none() || c.creation.as_ref().is_none_or(|proof| proof.oid != base) {
                return Ok(SubmissionOutcome::Failed(fail));
            }
            if !delete_owned(repo, c, root, hooks, &base).await? {
                return Ok(SubmissionOutcome::Failed(MOVED));
            }
        }
        if c.artifact.is_none() {
            return Ok(SubmissionOutcome::Failed(LEGACY));
        }
        if c.attempt > triage_engine::DEFAULT_JOB_MAX_ATTEMPTS {
            return Ok(SubmissionOutcome::Failed("SUBMISSION_ATTEMPTS_EXHAUSTED"));
        }
        let submission = ProposalSubmission::from_claim(c)?;
        match self
            .write_branch(&submission, Some((repo.clone(), c.clone())))
            .await
        {
            Ok(sub) => Ok(SubmissionOutcome::Submitted(None, sub.commit_sha)),
            Err(err) if err.message == MOVED => Ok(SubmissionOutcome::Failed(MOVED)),
            Err(_) => Ok(c.retry("GIT_SUBMISSION_FAILED")),
        }
    }
    async fn submit_proposal(
        &self,
        proposal: &ProposalSubmission<'_>,
    ) -> Result<PrSubmission, TriageError> {
        self.write_branch(proposal, None).await
    }
}
impl LocalBranchPrSink {
    async fn write_branch(
        &self,
        proposal: &ProposalSubmission<'_>,
        context: Option<(SqlxHermesRepository, ProposalClaim)>,
    ) -> Result<PrSubmission, TriageError> {
        validate_branch_name(proposal.branch_name)?;
        let validated_content = validate_proposed_skill_content(
            proposal.target_path,
            proposal.segment,
            proposal.proposed_content,
        )?;
        let regression_write = match proposal
            .regression_case_yaml
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw_yaml) => {
                let reg_path = regression_proposal_path_for_branch(proposal.branch_name)?;
                let validated_yaml = validate_regression_case_yaml(raw_yaml)?;
                Some((reg_path, validated_yaml))
            }
            None => None,
        };

        let repo_root = self.repo_root.clone();
        let base_ref = context
            .as_ref()
            .and_then(|(_, c)| c.artifact.as_ref())
            .map(|a| a.base_commit_sha.clone())
            .unwrap_or_else(|| self.base_ref.clone());
        let target_owned = proposal.target_path.to_string();
        let branch_owned = proposal.branch_name.to_string();
        let commit_msg = format!(
            "{}\n\n{}\n\n{}",
            proposal.title,
            proposal.diff_summary,
            proposal.markers()
        );
        let moved = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = moved.clone();

        let result=tokio::task::spawn_blocking(move || {
            let tmp = TempDir::new().map_err(|err| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    format!("failed to create TempDir: {err}"),
                )
            })?;
            let hooks_dir = tmp.path().join("empty-hooks");
            fs::create_dir_all(&hooks_dir).map_err(|err| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    format!("failed to create empty hooks dir: {err}"),
                )
            })?;
            let wt_dir = tmp.path().join("wt");
            let wt_str = wt_dir.to_string_lossy().to_string();

            // Fence stale claimants before creating the ref. record_creation
            // checks ownership again after Git succeeds.
            if let Some((repo, claim)) = &context {
                if !tokio::runtime::Handle::current().block_on(
                    repo.renew_proposal_lease(claim, triage_engine::HERMES_JOB_LEASE_SECS, Utc::now())
                )? {
                    return Err(conflict("STALE_CREATION"));
                }
            }
            // Fail if branch already exists (forbid -B).
            run_git(
                &repo_root,
                &hooks_dir,
                &[
                    "worktree",
                    "add",
                    "-b",
                    &branch_owned,
                    "--",
                    &wt_str,
                    &base_ref,
                ],
            )?;
            let mut guard = WorktreeGuard {
                repo_root: repo_root.clone(),
                hooks_dir: hooks_dir.clone(),
                wt_dir: wt_dir.clone(),
                committed:false,cleanup:None,moved:flag,
            };
            if let Some((repo,mut c))=context{
                let token=Uuid::new_v4();
                let a=c.artifact.as_ref().ok_or_else(||conflict(LEGACY))?;
                let marker=serde_json::json!({"proposal_id":c.proposal.proposal_id,"branch_name":branch_owned,"base_commit_sha":base_ref,
                    "artifact_sha256":a.artifact_sha256,"creation_token":token,"lease_owner":c.owner});
                if !tokio::runtime::Handle::current().block_on(repo.record_creation(&c,token,&wt_str,Utc::now()))?{return Err(conflict("STALE_CREATION"))}
                c.creation=Some(triage_engine::db::repositories::hermes::GitCreation{token,oid:base_ref.clone(),path:wt_str.clone()});
                guard.cleanup=Some((repo,c));
                use std::io::Write;
                let mut sentinel=fs::File::create_new(wt_dir.join(".hermes-reservation.json")).map_err(|_|conflict(FOREIGN))?;
                sentinel.write_all(marker.to_string().as_bytes()).and_then(|()|sentinel.sync_all()).map_err(|_|conflict("GIT_SENTINEL_IO"))?;
            }

            write_worktree_file_no_symlinks(&wt_dir, &target_owned, validated_content.as_bytes())?;
            let regression_case_path = if let Some((reg_path, reg_yaml)) = regression_write {
                write_worktree_file_no_symlinks(&wt_dir, &reg_path, reg_yaml.as_bytes())?;
                Some(reg_path)
            } else {
                None
            };

            let mut add_args: Vec<&str> = vec!["add", "--", &target_owned];
            let mut commit_args: Vec<&str> = vec![
                "-c",
                "user.name=hermes-eval",
                "-c",
                "user.email=hermes-eval@local.invalid",
                "commit",
                "-m",
                &commit_msg,
                "--",
                &target_owned,
            ];
            if let Some(ref reg_path) = regression_case_path {
                add_args.push(reg_path.as_str());
                commit_args.push(reg_path.as_str());
            }

            run_git(&wt_dir, &hooks_dir, &add_args)?;
            run_git(&wt_dir, &hooks_dir, &commit_args)?;
            guard.committed=true;
            let commit_sha = run_git(&wt_dir, &hooks_dir, &["rev-parse", "HEAD"])?;

            Ok(PrSubmission {
                branch_name: branch_owned,
                pr_url: None,
                commit_sha: Some(commit_sha),
                regression_case_path,
            })
        })
        .await
        .map_err(|err| {
            TriageError::new(
                TriageErrorCode::Internal,
                format!("git worktree task panicked: {err}"),
            )
        })?;
        if moved.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(conflict(MOVED));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_core::SopSegment;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[tokio::test]
    async fn local_branch_sink_creates_isolated_branch_without_touching_main() {
        let tmp = TempDir::new().expect("tmp");
        let repo = tmp.path().to_path_buf();
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.name", "tester"]);
        git(&repo, &["config", "user.email", "tester@local.invalid"]);
        fs::create_dir_all(repo.join("skills")).expect("mkdir");
        let initial =
            "---\nsegment: EBIS\nversion: 1\nupdated_at: 2026-12-04\n---\n\n# EBIS\nBase.\n";
        fs::write(repo.join("skills/ebis.md"), initial).expect("write");
        fs::write(repo.join("soul.md"), "# Immutable Soul\n").expect("write soul");
        fs::write(repo.join("CONSTRAINTS.md"), "# Immutable Constraints\n")
            .expect("write constraints");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "init"]);

        let main_before = git(&repo, &["rev-parse", "main"]);
        let sink = LocalBranchPrSink::new(repo.clone(), "main").expect("sink");
        let updated =
            "---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-04\n---\n\n# EBIS\nUpdated.\n";
        let branch = "hermes/skill-ebis-20261204-deadbeef";

        let sub = sink
            .submit_proposal(&ProposalSubmission {
                proposal_id: uuid::Uuid::nil(),
                artifact_sha256: &"a".repeat(64),
                segment: SopSegment::Ebis,
                target_path: "skills/ebis.md",
                branch_name: branch,
                title: "chore(skills): tighten EBIS",
                diff_summary: "summary",
                proposed_content: updated,
                regression_case_yaml: None,
            })
            .await
            .expect("submit");
        assert_eq!(sub.branch_name, branch);
        assert!(sub.commit_sha.is_some());
        assert!(sub.regression_case_path.is_none());

        // main must be 100% untouched!
        let main_after = git(&repo, &["rev-parse", "main"]);
        assert_eq!(main_before, main_after);
        assert_eq!(
            fs::read_to_string(repo.join("skills/ebis.md")).expect("read"),
            initial
        );

        // Duplicate branch must fail (forbid -B overwrite)
        assert!(sink
            .submit_proposal(&ProposalSubmission {
                proposal_id: uuid::Uuid::nil(),
                artifact_sha256: &"a".repeat(64),
                segment: SopSegment::Ebis,
                target_path: "skills/ebis.md",
                branch_name: branch,
                title: "dup",
                diff_summary: "dup",
                proposed_content: updated,
                regression_case_yaml: None,
            })
            .await
            .is_err());

        // soul.md and CONSTRAINTS.md must remain immutable and forbidden
        for forbidden_target in ["soul.md", "CONSTRAINTS.md"] {
            let err = sink
                .submit_proposal(&ProposalSubmission {
                    proposal_id: uuid::Uuid::nil(),
                    artifact_sha256: &"a".repeat(64),
                    segment: SopSegment::Ebis,
                    target_path: forbidden_target,
                    branch_name: "hermes/skill-ebis-20261204-cafebabe",
                    title: "bad",
                    diff_summary: "bad",
                    proposed_content: updated,
                    regression_case_yaml: None,
                })
                .await
                .expect_err("forbid immutable target");
            assert_eq!(err.code, TriageErrorCode::ProposalTargetForbidden);
        }
    }

    #[tokio::test]
    async fn local_branch_sink_writes_scrubbed_regression_case_yaml_alongside_skill() {
        let tmp = TempDir::new().expect("tmp");
        let repo = tmp.path().to_path_buf();
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.name", "tester"]);
        git(&repo, &["config", "user.email", "tester@local.invalid"]);
        fs::create_dir_all(repo.join("skills")).expect("mkdir");
        fs::write(
            repo.join("skills/ebis.md"),
            "---\nsegment: EBIS\nversion: 1\nupdated_at: 2026-12-04\n---\n\n# EBIS\nBase.\n",
        )
        .expect("write");
        fs::write(repo.join("soul.md"), "# Immutable Soul\n").expect("write soul");
        fs::write(repo.join("CONSTRAINTS.md"), "# Immutable Constraints\n")
            .expect("write constraints");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "init"]);

        let main_before = git(&repo, &["rev-parse", "main"]);
        let sink = LocalBranchPrSink::new(repo.clone(), "main").expect("sink");
        let updated =
            "---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-06\n---\n\n# EBIS\nUpdated.\n";
        let branch = "hermes/skill-ebis-20261206-deadbeef";
        let regression_yaml = "- id: \"NCX-HERMES-EBIS-20261206-deadbeef\"\n  category: \"hermes_regression_draft\"\n  segment: \"EBIS\"\n  notes: \"password=SuperSecretValue123\"\n  turns:\n    - user: \"EBIS keystore error\"\n      expected_behavior: \"Sertakan sitasi SOP aktif.\"\n";

        let sub = sink
            .submit_proposal(&ProposalSubmission {
                proposal_id: uuid::Uuid::nil(),
                artifact_sha256: &"a".repeat(64),
                segment: SopSegment::Ebis,
                target_path: "skills/ebis.md",
                branch_name: branch,
                title: "chore(skills): tighten EBIS",
                diff_summary: "summary",
                proposed_content: updated,
                regression_case_yaml: Some(regression_yaml),
            })
            .await
            .expect("submit with regression case");

        let expected_reg_path = "evals/golden_dataset/proposals/skill-ebis-20261206-deadbeef.yaml";
        assert_eq!(sub.regression_case_path.as_deref(), Some(expected_reg_path));
        assert_eq!(git(&repo, &["rev-parse", "main"]), main_before);

        let changed_files = git(&repo, &["diff", "--name-only", &format!("main..{branch}")]);
        let mut files: Vec<&str> = changed_files.lines().collect();
        files.sort_unstable();
        assert_eq!(files, vec![expected_reg_path, "skills/ebis.md"]);

        let committed_yaml = git(&repo, &["show", &format!("{branch}:{expected_reg_path}")]);
        assert!(committed_yaml.contains("NCX-HERMES-EBIS-20261206-deadbeef"));
        assert!(!committed_yaml.contains("SuperSecretValue123"));
        assert!(!repo.join(expected_reg_path).exists());

        // Regression YAML with forbidden literal IP must fail BEFORE creating any branch.
        let bad_branch = "hermes/skill-ebis-20261206-feedface";
        let ip_err = sink
            .submit_proposal(&ProposalSubmission {
                proposal_id: uuid::Uuid::nil(),
                artifact_sha256: &"a".repeat(64),
                segment: SopSegment::Ebis,
                target_path: "skills/ebis.md",
                branch_name: bad_branch,
                title: "bad ip",
                diff_summary: "bad ip",
                proposed_content: updated,
                regression_case_yaml: Some("- user: \"cek server 192.168.10.22\"\n"),
            })
            .await
            .expect_err("must reject literal IP in regression YAML");
        assert_eq!(ip_err.code, TriageErrorCode::InvalidArgument);
        let branches = git(&repo, &["branch", "--list", bad_branch]);
        assert!(
            branches.is_empty(),
            "rejected proposal must not create branch"
        );
    }

    #[tokio::test]
    async fn strict_adoption_and_compare_delete_preserve_moved_and_foreign_tips() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        let hooks = TempDir::new().unwrap();
        git(root, &["init", "-b", "main"]);
        git(root, &["config", "user.name", "fixture"]);
        git(root, &["config", "user.email", "fixture@local.invalid"]);
        fs::create_dir(root.join("skills")).unwrap();
        fs::write(root.join("skills/ebis.md"), "baseline").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "init"]);
        let base = git(root, &["rev-parse", "main"]);
        let c = crate::proposal::fixture_claim(base.clone());
        let sink = LocalBranchPrSink::new(root.to_path_buf(), "main").unwrap();
        let db = SqlxHermesRepository::new(
            sqlx::postgres::PgPoolOptions::new()
                .connect_lazy("postgres://127.0.0.1:1/unused")
                .unwrap(),
        );
        let branch = c.proposal.branch_name.as_str();
        git(root, &["branch", branch, &base]);
        assert_eq!(
            sink.deliver(&db, &c).await.unwrap(),
            SubmissionOutcome::Failed(FOREIGN)
        );
        assert_eq!(git(root, &["rev-parse", branch]), base);
        // Simulate a writer moving the ref between the read and CAS.
        let moved = git(
            root,
            &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "foreign"],
        );
        git(
            root,
            &["update-ref", &format!("refs/heads/{branch}"), &moved, &base],
        );
        assert!(!compare_delete(root, hooks.path(), branch, &base));
        assert_eq!(git(root, &["rev-parse", branch]), moved);
        assert_eq!(
            sink.deliver(&db, &c).await.unwrap(),
            SubmissionOutcome::Failed(FOREIGN)
        );
        let mut own = c.clone();
        own.proposal.branch_name = "hermes/skill-ebis-20261204-cafebabe".into();
        let sub = ProposalSubmission::from_claim(&own).unwrap();
        let sha = sink
            .submit_proposal(&sub)
            .await
            .unwrap()
            .commit_sha
            .unwrap();
        assert_eq!(
            sink.deliver(&db, &own).await.unwrap(),
            SubmissionOutcome::Submitted(None, Some(sha.clone()))
        );
        let mut bad = own.clone();
        bad.proposal.proposal_id = Uuid::new_v4();
        assert_eq!(
            sink.deliver(&db, &bad).await.unwrap(),
            SubmissionOutcome::Failed(FOREIGN)
        );
        let mut legacy = own.clone();
        legacy.artifact = None;
        let tree = git(root, &["rev-parse", &format!("{sha}^{{tree}}")]);
        let msg = format!("{}\n\n{}", sub.title, sub.diff_summary);
        let make = |tree: &str| {
            git(
                root,
                &[
                    "-c",
                    "user.name=hermes-eval",
                    "-c",
                    "user.email=hermes-eval@local.invalid",
                    "commit-tree",
                    tree,
                    "-p",
                    &base,
                    "-m",
                    &msg,
                ],
            )
        };
        let old = make(&tree);
        let reference = format!("refs/heads/{}", sub.branch_name);
        git(root, &["update-ref", &reference, &old, &sha]);
        assert_eq!(
            sink.deliver(&db, &legacy).await.unwrap(),
            SubmissionOutcome::Submitted(None, Some(old.clone()))
        );
        fs::write(root.join("skills/ebis.md"), sub.proposed_content).unwrap();
        fs::write(root.join("other.md"), "unrelated").unwrap();
        git(root, &["add", "."]);
        let extra = make(&git(root, &["write-tree"]));
        git(root, &["update-ref", &reference, &extra, &old]);
        assert_eq!(
            sink.deliver(&db, &legacy).await.unwrap(),
            SubmissionOutcome::Failed(LEGACY)
        );
        assert_eq!(git(root, &["rev-parse", &reference]), extra);
    }

    #[tokio::test]
    async fn durable_local_creation_failure_and_abandoned_worktree_recovery() {
        use sqlx::{
            postgres::{PgConnectOptions, PgPoolOptions},
            AssertSqlSafe,
        };
        use triage_engine::{db::repositories::hermes::RunLease, HermesRepository};
        let Ok(url) = std::env::var("TRIAGE_TEST_DATABASE_URL") else {
            return;
        };
        let schema = format!("hermes_git_{}", Uuid::new_v4().simple());
        let pool = PgPoolOptions::new()
            .connect_with(
                url.parse::<PgConnectOptions>()
                    .unwrap()
                    .options([("search_path", schema.as_str())]),
            )
            .await
            .unwrap();
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&pool)
            .await
            .unwrap();
        triage_engine::MIGRATOR.run(&pool).await.unwrap();
        let db = SqlxHermesRepository::new(pool.clone());
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        git(root, &["init", "-b", "main"]);
        git(root, &["config", "user.name", "fixture"]);
        git(root, &["config", "user.email", "fixture@local.invalid"]);
        fs::create_dir(root.join("skills")).unwrap();
        fs::write(root.join("skills/ebis.md"), "base").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "init"]);
        let sink = LocalBranchPrSink::new(root.to_path_buf(), "main").unwrap();
        let base = sink.reservation_base().await.unwrap().unwrap();
        let fixture = crate::proposal::fixture_claim(base.clone());
        let p = &fixture.proposal;
        let lease = RunLease::standalone(p.run_id);
        sqlx::query("INSERT INTO eval_runs(run_id,evaluator_version,source_kind,status,lease_owner,lease_expires_at) VALUES ($1,'test','postgres','running',$2,now()+interval '1 hour')").bind(p.run_id).bind(&lease.owner).execute(&pool).await.unwrap();
        db.create_proposal(p.clone(), fixture.artifact.clone().unwrap(), &lease)
            .await
            .unwrap();
        let claim = db
            .claim_submission(p.proposal_id, "first", 60, Utc::now())
            .await
            .unwrap()
            .unwrap();
        let mut stale = claim.clone();
        stale.attempt += 1;
        assert_eq!(
            sink.deliver(&db, &stale).await.unwrap(),
            SubmissionOutcome::Retry("GIT_SUBMISSION_FAILED")
        );
        assert!(git(root, &["branch", "--list", &p.branch_name]).is_empty());
        // A deterministic signing failure occurs after worktree and evidence creation.
        git(root, &["config", "commit.gpgsign", "true"]);
        git(
            root,
            &["config", "gpg.program", "missing-hermes-test-signer"],
        );
        assert_eq!(
            sink.deliver(&db, &claim).await.unwrap(),
            SubmissionOutcome::Retry("GIT_SUBMISSION_FAILED")
        );
        assert!(git(root, &["branch", "--list", &p.branch_name]).is_empty());
        git(root, &["config", "commit.gpgsign", "false"]);
        let abandoned = TempDir::new().unwrap();
        let wt = abandoned.path().join("wt");
        let wt_str = wt.to_str().unwrap();
        git(
            root,
            &["worktree", "add", "-b", &p.branch_name, "--", wt_str, &base],
        );
        let token = Uuid::new_v4();
        assert!(db
            .record_creation(&claim, token, wt_str, Utc::now())
            .await
            .unwrap());
        fs::write(wt.join(".hermes-reservation.json"),serde_json::json!({"proposal_id":p.proposal_id,"branch_name":p.branch_name,"creation_token":token,"base_commit_sha":base,"artifact_sha256":fixture.artifact.as_ref().unwrap().artifact_sha256,"lease_owner":"first"}).to_string()).unwrap();
        sqlx::query("UPDATE skill_proposals SET reservation_lease_until=now()")
            .execute(&pool)
            .await
            .unwrap();
        let retry = db
            .claim_expired_proposal("second", 60, Utc::now())
            .await
            .unwrap()
            .unwrap();
        // A matching marker cannot authorize traversal, even to the same directory.
        let mut traversal = retry.clone();
        traversal.creation.as_mut().unwrap().path =
            wt.join("..").join("wt").to_str().unwrap().to_owned();
        assert_eq!(
            sink.deliver(&db, &traversal).await.unwrap(),
            SubmissionOutcome::Failed(FOREIGN)
        );
        assert!(wt.exists());
        let submitted = sink.deliver(&db, &retry).await.unwrap();
        assert!(!wt.exists());
        let sha = git(root, &["rev-parse", &p.branch_name]);
        assert_eq!(
            submitted,
            SubmissionOutcome::Submitted(None, Some(sha.clone()))
        );
        // Lost acknowledgement. Next claimant must adopt, never make a second commit.
        sqlx::query("UPDATE skill_proposals SET reservation_lease_until=now()")
            .execute(&pool)
            .await
            .unwrap();
        let adopted = db
            .claim_expired_proposal("third", 60, Utc::now())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sink.deliver(&db, &adopted).await.unwrap(), submitted);
        assert!(db.settle(&adopted, submitted, Utc::now()).await.unwrap());
        assert_eq!(git(root, &["rev-parse", &p.branch_name]), sha);
        assert_eq!(git(root, &["rev-parse", "main"]), base);
        sqlx::query(AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }
}
