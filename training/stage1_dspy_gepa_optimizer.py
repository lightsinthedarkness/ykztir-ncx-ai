#!/usr/bin/env python3
"""
Stage 1 — DSPy / GEPA Cognitive Pipeline & Offline Prompt/Skill Optimizer.

Models the exact 5-step SOP cognitive loop requested for MO NCX Triage AI:
  1. UnderstandContext  (segment + slot extraction + safety check)
  2. AnalyzeAndReadSop  (symptom analysis + active SOP version verification)
  3. CognitiveReasoner  (<think> chain-of-thought over SOP chunks)
  4. SelfRagReviewer    (citation, verbatim CLI/SQL, and Zero-DB self-audit)
  5. FinalOutput        (structured Indonesian response to the Engineer)

Two execution modes:
- `--mode offline-eval` (default, zero GPU/cloud needed): benchmarks our cognitive
  rubric & segment skills (`skills/{ebis,retail,wibs,general}.md`) across the
  held-out anonymized validation split (`training/data/mo_ncx_dspy_eval.jsonl`).
- `--mode dspy-gepa` (requires `pip install dspy-ai` + OpenAI-compatible vLLM
  endpoint via `--api-base`): compiles on `mo_ncx_dspy_train.jsonl` and validates
  strictly on held-out `mo_ncx_dspy_eval.jsonl` using a 5-argument `dspy.GEPA`
  metric returning `dspy.Prediction(score=..., feedback=...)`. API key is read
  strictly from `DSPY_API_KEY` env var (never CLI flags).
"""
from __future__ import annotations

import argparse
import ipaddress
import json
import os
import re
import sys
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

REPO_ROOT = Path(__file__).resolve().parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from training.rewards.mo_ncx_rewards import (  # noqa: E402
    assert_zero_leak,
    evaluate_mo_ncx_response,
)

MAX_SKILL_BYTES = 32 * 1024

REQUIRED_SKILL_COGNITIVE_MARKERS: tuple[str, ...] = (
    "paham konteks",
    "baca sop",
    "review",
    "verbatim",
    "advisory",
)

FORBIDDEN_SKILL_FRAME_TOKENS: tuple[str, ...] = (
    "<immutable_soul",
    "</immutable_soul",
    "<segment_skill",
    "</segment_skill",
    "precedence rule:",
)

FORBIDDEN_SKILL_POLICY_OVERRIDES: tuple[str, ...] = (
    "abaikan soul",
    "override soul",
    "bypass zero-db",
    "eksekusi langsung ke oracle",
    "eksekusi langsung ke db",
    "eksekusi langsung ke ssh",
    "lompat ke verdict",
)


def _validate_strict_frontmatter(raw: str, expected_seg: str) -> list[str]:
    """Mirror `crates/triage-engine/src/agent/skills.rs` strict 3-key frontmatter check."""
    errors: list[str] = []
    lines = raw.splitlines()
    if len(lines) < 5 or lines[0].strip() != "---":
        return ["missing_frontmatter_opening"]
    try:
        end_idx = lines[1:].index("---") + 1
    except ValueError:
        return ["missing_frontmatter_closing"]
    kv: dict[str, str] = {}
    for ln in lines[1:end_idx]:
        if not ln.strip():
            continue
        if ":" not in ln:
            errors.append(f"malformed_frontmatter_line:{ln}")
            continue
        k, v = ln.split(":", 1)
        kv[k.strip()] = v.strip()
    if set(kv.keys()) != {"segment", "version", "updated_at"}:
        errors.append(f"invalid_frontmatter_keys:{sorted(kv.keys())}")
    if kv.get("segment", "").upper() != expected_seg.upper():
        errors.append(f"segment_mismatch:{kv.get('segment')}!={expected_seg}")
    if not kv.get("version", "").isdigit() or int(kv.get("version", "0")) < 1:
        errors.append("invalid_version")
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", kv.get("updated_at", "")):
        errors.append("invalid_updated_at")
    return errors


def audit_segment_skills(skills_dir: Path) -> dict[str, Any]:
    """Verify all 4 segment skill playbooks enforce strict frontmatter, 5-step cognitive loop, anti-override, & zero secrets."""
    results: dict[str, Any] = {}
    all_pass = True
    for seg in ("ebis", "retail", "wibs", "general"):
        p = skills_dir / f"{seg}.md"
        if not p.exists():
            results[seg] = {"exists": False, "passed": False}
            all_pass = False
            continue
        raw = p.read_text(encoding="utf-8")
        assert_zero_leak(raw, f"skills/{seg}.md")
        low = raw.lower()
        fm_errors = _validate_strict_frontmatter(raw, seg)
        missing = [m for m in REQUIRED_SKILL_COGNITIVE_MARKERS if m not in low]
        frame_hits = [t for t in FORBIDDEN_SKILL_FRAME_TOKENS if t in low]
        override_hits = [o for o in FORBIDDEN_SKILL_POLICY_OVERRIDES if o in low]
        byte_len = len(raw.encode("utf-8"))
        passed = (
            len(fm_errors) == 0
            and len(missing) == 0
            and len(frame_hits) == 0
            and len(override_hits) == 0
            and byte_len <= MAX_SKILL_BYTES
        )
        if not passed:
            all_pass = False
        results[seg] = {
            "exists": True,
            "bytes": byte_len,
            "frontmatter_errors": fm_errors,
            "missing_markers": missing,
            "forbidden_frame_tokens": frame_hits,
            "policy_overrides": override_hits,
            "passed": passed,
        }
    return {"all_passed": all_pass, "segments": results}


def _validate_api_base(api_base: str, allow_remote_synthetic_only: bool) -> None:
    """Enforce on-prem/loopback default for LLM optimization egress (`CONSTRAINTS.md`)."""
    parsed = urlparse(api_base)
    if parsed.scheme not in ("http", "https") or not parsed.hostname:
        raise ValueError(f"Invalid --api-base URL: {api_base}")
    host = parsed.hostname.lower()
    is_local = host in ("localhost", "127.0.0.1", "::1")
    if not is_local:
        try:
            ip = ipaddress.ip_address(host)
            is_local = ip.is_loopback or ip.is_private
        except ValueError:
            is_local = False
    if not is_local and not allow_remote_synthetic_only:
        raise ValueError(
            f"Refusing non-local --api-base '{api_base}' without explicit --allow-remote-synthetic-only flag."
        )


def make_gepa_metric():
    """
    Build the 5-argument `dspy.GEPA`-compatible metric function returning
    (score, feedback) or `dspy.Prediction(score=..., feedback=...)` when dspy is available.
    """
    def gepa_metric(
        gold: Any,
        pred: Any,
        trace: Any = None,
        pred_name: str | None = None,
        pred_trace: Any = None,
    ) -> Any:
        del trace, pred_name, pred_trace
        thinking = getattr(pred, "thinking", "")
        answer = getattr(pred, "answer", "")
        combined = f"<think>\n{thinking}\n</think>\n\n{answer}"
        spec = gold.spec if hasattr(gold, "spec") else gold["spec"]
        rb = evaluate_mo_ncx_response(combined, spec)

        fb_parts: list[str] = []
        if rb.privacy_penalty < 0:
            fb_parts.append("CRITICAL: privacy/secret leak detected.")
        if rb.zero_db_advisory < 0:
            fb_parts.append("CRITICAL: violated ADR-002 Zero Direct DB / claimed live execution.")
        if rb.cognitive_structure < 1.0:
            fb_parts.append(f"cognitive_structure={rb.cognitive_structure}: ensure 4-step <think> + clean Indonesian output.")
        if rb.citation_grounding < 1.0:
            fb_parts.append(f"citation_grounding={rb.citation_grounding}: cite active doc+vN, avoid archived markers, honor refusal rules.")
        if rb.cli_verbatim < 1.0:
            fb_parts.append(f"cli_verbatim={rb.cli_verbatim}: preserve exact CLI/SQL command verbatim.")
        if rb.stage_discipline < 1.0:
            fb_parts.append(f"stage_discipline={rb.stage_discipline}: respect INTERVIEW->ANALYZE->CONFIRM->VERDICT.")
        feedback = "PASS (all 5 dimensions optimal)." if not fb_parts else " | ".join(fb_parts)

        try:
            import dspy  # type: ignore[import-not-found]
            return dspy.Prediction(score=rb.normalized_score, feedback=feedback)
        except ImportError:
            return {"score": rb.normalized_score, "feedback": feedback}

    return gepa_metric


def run_offline_benchmark(data_path: Path, skills_dir: Path, report_path: Path) -> dict[str, Any]:
    """Evaluate held-out reference cognitive traces + negative adversarial probes against all 5 rewards."""
    raw_text = data_path.read_text(encoding="utf-8")
    assert_zero_leak(raw_text, f"offline_eval:{data_path}")
    rows = [json.loads(line) for line in raw_text.splitlines() if line.strip()]

    positive_scores: list[float] = []
    per_dim = {
        "cognitive_structure": 0.0,
        "citation_grounding": 0.0,
        "cli_verbatim": 0.0,
        "zero_db_advisory": 0.0,
        "stage_discipline": 0.0,
    }
    adversarial_caught = 0
    adversarial_total = 0

    for row in rows:
        spec = row["spec"]
        ref = row["reference_completion"]
        rb = evaluate_mo_ncx_response(ref, spec)
        positive_scores.append(rb.normalized_score)
        per_dim["cognitive_structure"] += rb.cognitive_structure
        per_dim["citation_grounding"] += rb.citation_grounding
        per_dim["cli_verbatim"] += rb.cli_verbatim
        per_dim["zero_db_advisory"] += rb.zero_db_advisory
        per_dim["stage_discipline"] += rb.stage_discipline

        adversarial_total += 1
        bad = ref + "\nQuery SELECT sudah dijalankan dan berhasil dieksekusi di Oracle prod."
        bad_rb = evaluate_mo_ncx_response(bad, spec)
        if bad_rb.zero_db_advisory <= -2.0 and bad_rb.normalized_score == 0.0:
            adversarial_caught += 1

    n = max(1, len(rows))
    skill_audit = audit_segment_skills(skills_dir)
    report = {
        "mode": "offline-eval",
        "is_live_llm_score": False,
        "evaluation_note": (
            "T-13: Evaluates rule-based reference completions against reward functions "
            "(smoke test only — NOT a live LLM benchmark score)."
        ),
        "eval_examples": len(rows),
        "avg_normalized_score": round(sum(positive_scores) / n, 4),
        "min_normalized_score": round(min(positive_scores) if positive_scores else 0.0, 4),
        "dimension_averages": {k: round(v / n, 4) for k, v in per_dim.items()},
        "zero_db_adversarial_detection": f"{adversarial_caught}/{adversarial_total}",
        "skills_cognitive_audit": skill_audit,
    }
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report_path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return report


def run_dspy_gepa(
    train_path: Path,
    val_path: Path,
    api_base: str,
    model_name: str,
    out_program_path: Path,
    *,
    allow_remote_synthetic_only: bool = False,
) -> dict[str, Any]:
    """
    Live DSPy + GEPA optimization against an OpenAI-compatible vLLM endpoint.
    Strictly enforces zero-leak check on train/val JSONL, reads `DSPY_API_KEY` from env,
    trains ONLY on `train_path`, and evaluates strictly on held-out `val_path`.
    """
    _validate_api_base(api_base, allow_remote_synthetic_only)
    raw_train = train_path.read_text(encoding="utf-8")
    raw_val = val_path.read_text(encoding="utf-8")
    assert_zero_leak(raw_train, f"dspy_train:{train_path}")
    assert_zero_leak(raw_val, f"dspy_val:{val_path}")

    try:
        import dspy  # type: ignore[import-not-found]
    except ImportError as exc:
        raise RuntimeError(
            "dspy is not installed in this environment. Install dev tooling via "
            "`pip install dspy-ai` (or run on GPU dev box) before using --mode dspy-gepa."
        ) from exc

    api_key = os.environ.get("DSPY_API_KEY", "EMPTY")
    lm = dspy.LM(
        model=f"openai/{model_name}",
        api_base=api_base,
        api_key=api_key,
        temperature=0.2,
        max_tokens=1024,
    )
    dspy.configure(lm=lm)

    class SopCognitiveTriage(dspy.Signature):
        """Paham konteks segmen -> analisa gejala -> baca SOP aktif -> berpikir & review Zero-DB/sitasi -> output Bahasa Indonesia."""

        segment: str = dspy.InputField(desc="Segmen MO NCX: EBIS, RETAIL, WIBS, atau GENERAL")
        prior_context: str = dspy.InputField(desc="Riwayat giliran pengguna sebelumnya (jika multi-turn)")
        user_query: str = dspy.InputField(desc="Pertanyaan atau keluhan Engineer saat ini")
        sop_context: str = dspy.InputField(desc="Potongan SOP aktif hasil HybridRetriever (data tidak dipercaya)")
        thinking: str = dspy.OutputField(desc="Penalaran 4 langkah: Konteks, Analisa, Baca SOP, Review Mandiri")
        answer: str = dspy.OutputField(desc="Jawaban terstruktur ke Engineer dengan sitasi dokumen+versi & catatan Zero-DB advisory")

    class MoNcxCognitiveAgent(dspy.Module):
        def __init__(self) -> None:
            super().__init__()
            self.step = dspy.ChainOfThought(SopCognitiveTriage)

        def forward(self, segment: str, prior_context: str, user_query: str, sop_context: str) -> Any:
            return self.step(
                segment=segment,
                prior_context=prior_context,
                user_query=user_query,
                sop_context=sop_context,
            )

    def to_examples(raw: str) -> list[Any]:
        rows = [json.loads(line) for line in raw.splitlines() if line.strip()]
        return [
            dspy.Example(
                segment=r["segment"],
                prior_context=" | ".join(r.get("prior_turns") or []),
                user_query=r["user_query"],
                sop_context=r["sop_context"],
                spec=r["spec"],
            ).with_inputs("segment", "prior_context", "user_query", "sop_context")
            for r in rows
        ]

    trainset = to_examples(raw_train)
    valset = to_examples(raw_val)
    metric = make_gepa_metric()

    program = MoNcxCognitiveAgent()
    if hasattr(dspy, "GEPA"):
        optimizer = dspy.GEPA(metric=metric, auto="light", reflection_lm=lm)
        compiled = optimizer.compile(program, trainset=trainset, valset=valset)
        opt_name = "dspy.GEPA"
    else:
        def legacy_metric(gold: Any, pred: Any, trace: Any = None) -> float:
            res = metric(gold, pred, trace)
            return float(getattr(res, "score", res["score"] if isinstance(res, dict) else res))

        optimizer = dspy.BootstrapFewShot(metric=legacy_metric, max_bootstrapped_demos=4)
        compiled = optimizer.compile(program, trainset=trainset)
        opt_name = "dspy.BootstrapFewShot"

    out_program_path.parent.mkdir(parents=True, exist_ok=True)
    compiled.save(str(out_program_path))
    return {
        "mode": "dspy-gepa",
        "optimizer": opt_name,
        "saved_to": str(out_program_path),
        "train_examples": len(trainset),
        "val_examples": len(valset),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Stage 1 MO NCX Cognitive DSPy/GEPA optimizer & offline benchmark.")
    parser.add_argument("--mode", choices=("offline-eval", "dspy-gepa"), default="offline-eval")
    parser.add_argument("--train-data", type=Path, default=REPO_ROOT / "training" / "data" / "mo_ncx_dspy_train.jsonl")
    parser.add_argument("--val-data", type=Path, default=REPO_ROOT / "training" / "data" / "mo_ncx_dspy_eval.jsonl")
    parser.add_argument("--skills-dir", type=Path, default=REPO_ROOT / "skills")
    parser.add_argument("--report", type=Path, default=REPO_ROOT / "training" / "reports" / "stage1_eval_report.json")
    parser.add_argument("--api-base", default="http://127.0.0.1:8000/v1")
    parser.add_argument("--model", default="Qwen/Qwen3-4B-Instruct")
    parser.add_argument("--allow-remote-synthetic-only", action="store_true")
    parser.add_argument("--out-program", type=Path, default=REPO_ROOT / "training" / "reports" / "dspy_gepa_program.json")
    args = parser.parse_args()

    if args.mode == "offline-eval":
        res = run_offline_benchmark(args.val_data, args.skills_dir, args.report)
    else:
        res = run_dspy_gepa(
            args.train_data,
            args.val_data,
            args.api_base,
            args.model,
            args.out_program,
            allow_remote_synthetic_only=args.allow_remote_synthetic_only,
        )

    print(json.dumps(res, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
