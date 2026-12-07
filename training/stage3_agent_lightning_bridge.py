#!/usr/bin/env python3
"""
Stage 3 — Microsoft `agent-lightning` + `veRL` Non-Intrusive Bridge for `ykztir-ncx-ai`.

Converts anonymized MO NCX triage records into Agent-Lightning rollout JSONL spans
WITHOUT modifying the Pure-Rust `triage-engine` runtime (`ADR-003`).

Privacy Invariant (CONSTRAINTS.md — Fail-Closed BEFORE Scrubbing):
- Inspects every RAW unscrubbed input record (`json.dumps(rec)`) with `find_privacy_leaks()`
  FIRST. If ANY secret, token, private IP, IPv6, or internal email canary fires, the entire
  record is rejected immediately and counted in `rejected_for_privacy` (never silently
  masked into `"colab_safe": true`).
- Also verifies the final serialized rollout JSON with `find_privacy_leaks()` before writing.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path
from typing import Any, Iterable

REPO_ROOT = Path(__file__).resolve().parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from training.rewards.mo_ncx_rewards import (  # noqa: E402
    assert_zero_leak,
    evaluate_mo_ncx_response,
    find_privacy_leaks,
)


def export_agent_lightning_rollouts(
    records: Iterable[dict[str, Any]],
    out_path: Path,
) -> dict[str, Any]:
    """
    Convert strictly clean anonymized MO NCX records into Agent-Lightning rollout JSONL.
    Any raw record triggering a privacy canary is rejected fail-closed.
    """
    exported: list[dict[str, Any]] = []
    rejected_for_privacy = 0

    for rec in records:
        # Fail-closed leak check on the ENTIRE raw unscrubbed input record first
        raw_serialized = json.dumps(rec, ensure_ascii=False)
        if find_privacy_leaks(raw_serialized):
            rejected_for_privacy += 1
            continue

        case_id = str(rec.get("id", "unknown"))
        seg = str(rec.get("segment", "GENERAL")).upper()
        spec = dict(rec.get("spec") or {})
        raw_prompt = str(rec.get("user_query", ""))
        raw_sop = str(rec.get("sop_context", ""))
        raw_completion = str(rec.get("reference_completion", ""))

        rb = evaluate_mo_ncx_response(raw_completion, spec)
        rollout = {
            "rollout_id": f"agl-{case_id}",
            "agent_harness": "ykztir-ncx-ai/triage-engine",
            "segment": seg,
            "prior_turns": list(rec.get("prior_turns") or []),
            "spans": [
                {"step": "context_and_slot", "input": raw_prompt},
                {"step": "sop_hybrid_retrieval", "observation": raw_sop},
                {"step": "cognitive_reason_and_review", "output": raw_completion},
            ],
            "reward": rb.grpo_total,
            "normalized_reward": rb.normalized_score,
            "reward_breakdown": {
                "cognitive_structure": rb.cognitive_structure,
                "citation_grounding": rb.citation_grounding,
                "cli_verbatim": rb.cli_verbatim,
                "zero_db_advisory": rb.zero_db_advisory,
                "stage_discipline": rb.stage_discipline,
                "privacy_penalty": rb.privacy_penalty,
            },
            "colab_safe": True,
        }
        # Final defense-in-depth check on serialized rollout (never crashes batch mid-way)
        if find_privacy_leaks(json.dumps(rollout, ensure_ascii=False)):
            rejected_for_privacy += 1
            continue
        exported.append(rollout)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("w", encoding="utf-8", newline="\n") as fp:
        for row in exported:
            fp.write(json.dumps(row, ensure_ascii=False) + "\n")

    try:
        display_out = str(out_path.resolve().relative_to(REPO_ROOT.resolve())).replace("\\", "/")
    except ValueError:
        display_out = str(out_path)

    return {
        "exported_rollouts": len(exported),
        "rejected_for_privacy": rejected_for_privacy,
        "output_path": display_out,
    }


def build_agent_lightning_verl_yaml_template() -> str:
    """Emit a declarative blueprint YAML template for Microsoft Agent-Lightning + veRL."""
    cfg = """# TEMPLATE Blueprint — Microsoft Agent-Lightning + veRL GRPO for ykztir-ncx-ai
# Note: Map keys to your installed `agentlightning` + `verl` Hydra CLI flags on your GPU cluster.
# Runs strictly outside the Pure-Rust backend (`ADR-003`).

algorithm:
  adv_estimator: grpo
  group_size: 8
  kl_ctrl:
    kl_coef: 0.04

actor_rollout_ref:
  model:
    path: Qwen/Qwen3-8B
  rollout:
    name: vllm
    prompt_length: 3072
    response_length: 1024

agent_lightning_gateway:
  mode: non_intrusive_proxy
  agent_harness: ykztir-ncx-ai/triage-engine
  reject_raw_on_privacy_canary: true

data:
  train_files: training/data/mo_ncx_agent_lightning_rollouts.jsonl
  val_files: training/data/mo_ncx_grpo_val.jsonl
  privacy_mode: anonymized_synthetic_only

custom_reward_function:
  path: training/rewards/mo_ncx_rewards.py
  hermes_jev_integration:
    enabled: true
    source: crates/hermes-eval
    anonymize_required: true
"""
    assert_zero_leak(cfg, "agent_lightning_yaml")
    return cfg


def main() -> int:
    # Export strictly from train split so RL rollouts never leak held-out validation
    train_path = REPO_ROOT / "training" / "data" / "mo_ncx_dspy_train.jsonl"
    if not train_path.exists():
        print("ERROR: Run training/stage1_dataset_builder.py first.", file=sys.stderr)
        return 1

    rows = [json.loads(ln) for ln in train_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
    out_rollouts = REPO_ROOT / "training" / "data" / "mo_ncx_agent_lightning_rollouts.jsonl"
    stats = export_agent_lightning_rollouts(rows, out_rollouts)

    cfg_path = REPO_ROOT / "training" / "configs" / "agent_lightning_verl_mo_ncx.yaml"
    cfg_path.parent.mkdir(parents=True, exist_ok=True)
    cfg_path.write_text(build_agent_lightning_verl_yaml_template(), encoding="utf-8")
    stats["verl_template_written"] = str(cfg_path.relative_to(REPO_ROOT)).replace("\\", "/")
    print(json.dumps(stats, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
