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

use tempfile::TempDir;
use triage_engine::{TriageError, TriageErrorCode};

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

#[async_trait::async_trait]
impl GitPrSink for LocalBranchPrSink {
    async fn submit_proposal(
        &self,
        proposal: &ProposalSubmission<'_>,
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
        let base_ref = self.base_ref.clone();
        let target_owned = proposal.target_path.to_string();
        let branch_owned = proposal.branch_name.to_string();
        let commit_msg = format!("{}\n\n{}", proposal.title, proposal.diff_summary);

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
        })?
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
}
