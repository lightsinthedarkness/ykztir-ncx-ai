//! Offline-first `LocalBranchPrSink` (spec §4.4, §2 H3, Gate G1 v2 minor note #3):
//! - Uses an isolated temporary worktree (`git worktree add -b <branch> -- <wt> <base_ref>`)
//!   inside `tempfile::TempDir` with guaranteed RAII `git worktree remove --force`.
//! - Never modifies the live working tree, index, or `main`/`master`.
//! - Disables git hooks via a portable empty directory inside `TempDir`, sets
//!   `GIT_TERMINAL_PROMPT=0` and `GIT_CONFIG_NOSYSTEM=1`, uses `Command::new("git")` (0 shell),
//!   and verifies non-symlink target inside the worktree before writing.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sop_core::SopSegment;
use tempfile::TempDir;
use triage_engine::{TriageError, TriageErrorCode};

use crate::proposal::engine::{validate_branch_name, validate_proposed_skill_content};
use crate::proposal::{GitPrSink, PrSubmission};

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
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

struct WorktreeGuard {
    repo_root: PathBuf,
    hooks_dir: PathBuf,
    wt_dir: PathBuf,
}

impl Drop for WorktreeGuard {
    fn drop(&mut self) {
        let wt_str = self.wt_dir.to_string_lossy().to_string();
        let _ = run_git(
            &self.repo_root,
            &self.hooks_dir,
            &["worktree", "remove", "--force", "--", &wt_str],
        );
    }
}

#[async_trait::async_trait]
impl GitPrSink for LocalBranchPrSink {
    async fn submit_proposal(
        &self,
        segment: SopSegment,
        target_path: &str,
        branch_name: &str,
        title: &str,
        diff_summary: &str,
        proposed_content: &str,
    ) -> Result<PrSubmission, TriageError> {
        validate_branch_name(branch_name)?;
        let validated_content =
            validate_proposed_skill_content(target_path, segment, proposed_content)?;

        let repo_root = self.repo_root.clone();
        let base_ref = self.base_ref.clone();
        let target_owned = target_path.to_string();
        let branch_owned = branch_name.to_string();
        let commit_msg = format!("{title}\n\n{diff_summary}");

        tokio::task::spawn_blocking(move || {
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
            let _guard = WorktreeGuard {
                repo_root: repo_root.clone(),
                hooks_dir: hooks_dir.clone(),
                wt_dir: wt_dir.clone(),
            };

            let file_path = wt_dir.join(&target_owned);
            if let Some(parent) = file_path.parent() {
                if let Ok(pmeta) = fs::symlink_metadata(parent) {
                    if pmeta.file_type().is_symlink() {
                        return Err(TriageError::new(
                            TriageErrorCode::ProposalTargetForbidden,
                            "refusing to write under symlinked skills directory in worktree",
                        ));
                    }
                }
                fs::create_dir_all(parent).map_err(|err| {
                    TriageError::new(
                        TriageErrorCode::Internal,
                        format!("failed to create skill dir in worktree: {err}"),
                    )
                })?;
            }
            // Use symlink_metadata directly (never .exists()) so dangling symlinks cannot bypass.
            match fs::symlink_metadata(&file_path) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(TriageError::new(
                            TriageErrorCode::ProposalTargetForbidden,
                            "refusing to write to symlinked skill target in worktree",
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
            fs::write(&file_path, validated_content.as_bytes()).map_err(|err| {
                TriageError::new(
                    TriageErrorCode::Internal,
                    format!("failed to write skill in worktree: {err}"),
                )
            })?;

            run_git(&wt_dir, &hooks_dir, &["add", "--", &target_owned])?;
            run_git(
                &wt_dir,
                &hooks_dir,
                &[
                    "-c",
                    "user.name=hermes-eval",
                    "-c",
                    "user.email=hermes-eval@local.invalid",
                    "commit",
                    "-m",
                    &commit_msg,
                    "--",
                    &target_owned,
                ],
            )?;
            let commit_sha = run_git(&wt_dir, &hooks_dir, &["rev-parse", "HEAD"])?;

            Ok(PrSubmission {
                branch_name: branch_owned,
                pr_url: None,
                commit_sha: Some(commit_sha),
            })
        })
        .await
        .map_err(|err| {
            TriageError::new(
                TriageErrorCode::Internal,
                format!("git worktree task panicked: {err}"),
            )
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "init"]);

        let main_before = git(&repo, &["rev-parse", "main"]);
        let sink = LocalBranchPrSink::new(repo.clone(), "main").expect("sink");
        let updated =
            "---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-04\n---\n\n# EBIS\nUpdated.\n";
        let branch = "hermes/skill-ebis-20261204-deadbeef";

        let sub = sink
            .submit_proposal(
                SopSegment::Ebis,
                "skills/ebis.md",
                branch,
                "chore(skills): tighten EBIS",
                "summary",
                updated,
            )
            .await
            .expect("submit");
        assert_eq!(sub.branch_name, branch);
        assert!(sub.commit_sha.is_some());

        // main must be 100% untouched!
        let main_after = git(&repo, &["rev-parse", "main"]);
        assert_eq!(main_before, main_after);
        assert_eq!(
            fs::read_to_string(repo.join("skills/ebis.md")).expect("read"),
            initial
        );

        // Duplicate branch must fail (forbid -B overwrite)
        assert!(sink
            .submit_proposal(
                SopSegment::Ebis,
                "skills/ebis.md",
                branch,
                "dup",
                "dup",
                updated
            )
            .await
            .is_err());

        // soul.md must be forbidden
        let err = sink
            .submit_proposal(
                SopSegment::Ebis,
                "soul.md",
                "hermes/skill-ebis-20261204-cafebabe",
                "bad",
                "bad",
                updated,
            )
            .await
            .expect_err("forbid soul.md");
        assert_eq!(err.code, TriageErrorCode::ProposalTargetForbidden);
    }
}
