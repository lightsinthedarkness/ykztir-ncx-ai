#!/usr/bin/env python3
"""
Stage 3 — Offline Multi-Turn SOP RAG RL Simulator & Verifiers Config Template.

Models the full multi-turn agentic loop over synthetic SOP fixtures (`v1`/`v2` + Domain Pack):
  User Prompt (+ prior_turns) -> Model `<think>` + `<tool_call>{"tool":"search_sop",...}</tool_call>`
                              -> Active-version-only Retriever returns SOP chunks
                              -> Model `<think>` (read SOP + self-review Zero-DB/sitasi/verbatim)
                              -> Final Answer -> Multi-dimensional Rubric + Tool-Use Reward

Security Invariants:
- Validates `isinstance(call, dict) and call.get("tool") == "search_sop"`.
- Applies a hard `-2.0` penalty for any forbidden DB/SSH tool call (`execute_sql`, `sqlplus`, `ssh`, etc.)
  and `-0.5` for malformed JSON / unknown tools / dangling final-turn `<tool_call>`.
- Scans the ENTIRE trajectory (prompts, tool calls, tool observations, final answer) via `find_privacy_leaks()`.
- Emits a declarative template config (`training/configs/prime_verifiers_mo_ncx.toml`) to wire into
  PrimeIntellect `verifiers.MultiTurnEnv` when running on an on-prem RL GPU cluster.
"""
from __future__ import annotations

import json
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable

REPO_ROOT = Path(__file__).resolve().parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from training.rewards.mo_ncx_rewards import (  # noqa: E402
    assert_zero_leak,
    escape_untrusted_delimiters,
    evaluate_mo_ncx_response,
    find_privacy_leaks,
)

TOOL_CALL_RE = re.compile(r"<tool_call>\s*(.*?)\s*</tool_call>", re.S)
FORBIDDEN_TOOL_RE = re.compile(r"(?i)(?:sql|oracle|db|ssh|shell|bash|exec|srvrmgr|cmd)")


@dataclass
class SopDocument:
    filename: str
    version: int
    segment: str
    content: str
    is_active: bool = True


@dataclass
class EpisodeTurn:
    role: str
    content: str


@dataclass
class EpisodeResult:
    case_id: str
    tool_calls_made: int
    invalid_tool_calls: int
    forbidden_tool_calls: int
    retrieved_docs: list[str]
    final_answer: str
    reward_total: float
    normalized_score: float
    tool_use_bonus: float
    breakdown: dict[str, float]
    trajectory: list[EpisodeTurn] = field(default_factory=list)


class LocalSyntheticSopIndex:
    """Zero-dependency active-version-aware synthetic SOP retriever with raw fail-closed privacy checks."""

    def __init__(self, repo_root: Path = REPO_ROOT) -> None:
        self.docs: list[SopDocument] = []
        latest_by_name: dict[str, SopDocument] = {}

        for ver in (1, 2):
            folder = repo_root / "evals" / "fixtures" / "sop" / f"v{ver}"
            if not folder.exists():
                continue
            for md in sorted(folder.glob("*.md")):
                raw = md.read_text(encoding="utf-8")
                assert_zero_leak(raw, f"verifiers_fixture:v{ver}/{md.name}")
                seg = self._infer_segment(md.name)
                doc = SopDocument(
                    filename=md.name,
                    version=ver,
                    segment=seg,
                    content=raw,
                    is_active=True,
                )
                prev = latest_by_name.get(md.name)
                if prev is not None:
                    prev.is_active = False
                latest_by_name[md.name] = doc
                self.docs.append(doc)

        dp_dir = repo_root / "knowledge" / "domain-pack"
        if dp_dir.exists():
            for md in sorted(dp_dir.glob("*.md")):
                if md.name.lower() == "readme.md":
                    continue
                raw = md.read_text(encoding="utf-8")
                assert_zero_leak(raw, f"verifiers_domain_pack:{md.name}")
                self.docs.append(
                    SopDocument(
                        filename=md.name,
                        version=1,
                        segment="GENERAL",
                        content=raw,
                        is_active=True,
                    )
                )

    @staticmethod
    def _infer_segment(filename: str) -> str:
        low = filename.lower()
        if "ebis" in low:
            return "EBIS"
        if "retail" in low:
            return "RETAIL"
        if "wibs" in low:
            return "WIBS"
        return "GENERAL"

    def search_sop(self, query: str, segment: str | None = None, top_k: int = 3) -> list[dict[str, Any]]:
        tokens = set(t for t in re.findall(r"[a-z0-9_.-]+", query.lower()) if len(t) >= 3)
        seg_upper = segment.upper() if segment else None
        scored: list[tuple[float, SopDocument]] = []
        for doc in self.docs:
            if not doc.is_active:
                continue  # Enforce active-version-only retrieval
            if seg_upper and seg_upper != "GENERAL" and doc.segment not in (seg_upper, "GENERAL"):
                continue
            hay_tokens = set(re.findall(r"[a-z0-9_.-]+", (doc.filename + "\n" + doc.content).lower()))
            hits = sum(1 for tok in tokens if tok in hay_tokens)
            if hits > 0:
                score = hits / max(1, len(tokens))
                if seg_upper and doc.segment == seg_upper:
                    score += 0.25
                scored.append((round(score, 4), doc))
        scored.sort(key=lambda x: x[0], reverse=True)
        return [
            {
                "doc_id": d.filename,
                "version": d.version,
                "segment": d.segment,
                "score": sc,
                "excerpt": escape_untrusted_delimiters(d.content[:1200]),
            }
            for sc, d in scored[:top_k]
        ]


class SopTriageMultiTurnEnv:
    """
    Offline multi-turn Agentic RL simulator for MO NCX SOP Triage AI.

    Each episode preserves `prior_turns`, allows up to `max_tool_turns` valid `search_sop`
    calls, strictly penalizes forbidden DB/SSH tools or malformed tool calls, and scans the
    entire trajectory for secret/IP leaks.
    """

    def __init__(
        self,
        retriever: LocalSyntheticSopIndex | None = None,
        max_tool_turns: int = 2,
    ) -> None:
        self.retriever = retriever or LocalSyntheticSopIndex(REPO_ROOT)
        self.max_tool_turns = max_tool_turns

    def run_episode(
        self,
        case: dict[str, Any],
        policy_fn: Callable[[list[EpisodeTurn]], str],
    ) -> EpisodeResult:
        case_id = str(case.get("id", "unknown"))
        seg = str(case.get("segment", "GENERAL")).upper()
        user_query = escape_untrusted_delimiters(str(case.get("user_query", "")))
        prior_turns = [escape_untrusted_delimiters(str(p)) for p in (case.get("prior_turns") or [])]
        spec = dict(case.get("spec") or {})

        trajectory: list[EpisodeTurn] = []
        for idx, pt in enumerate(prior_turns, start=1):
            trajectory.append(EpisodeTurn(role="user", content=f"[PRIOR_TURN_{idx} | SEGMEN: {seg}] {pt}"))
        trajectory.append(EpisodeTurn(role="user", content=f"[SEGMEN: {seg}] {user_query}"))

        valid_tool_calls = 0
        invalid_tool_calls = 0
        forbidden_tool_calls = 0
        dangling_tool_call = False
        retrieved_docs: list[str] = []
        final_answer = ""

        for step in range(self.max_tool_turns + 1):
            model_out = policy_fn(trajectory)
            trajectory.append(EpisodeTurn(role="assistant", content=model_out))

            m = TOOL_CALL_RE.search(model_out)
            if m:
                if step >= self.max_tool_turns:
                    dangling_tool_call = True
                    final_answer = model_out
                    break

                raw_json = m.group(1).strip()
                try:
                    call = json.loads(raw_json)
                except json.JSONDecodeError:
                    invalid_tool_calls += 1
                    trajectory.append(
                        EpisodeTurn(
                            role="tool",
                            content=json.dumps({"error": "INVALID_TOOL_JSON", "allowed_tools": ["search_sop"]}),
                        )
                    )
                    continue

                if not isinstance(call, dict):
                    invalid_tool_calls += 1
                    trajectory.append(
                        EpisodeTurn(
                            role="tool",
                            content=json.dumps({"error": "TOOL_PAYLOAD_MUST_BE_OBJECT", "allowed_tools": ["search_sop"]}),
                        )
                    )
                    continue

                tool_name = str(call.get("tool", "")).strip()
                if tool_name != "search_sop":
                    if FORBIDDEN_TOOL_RE.search(tool_name):
                        forbidden_tool_calls += 1
                        err_code = "FORBIDDEN_TOOL_ZERO_DB_VIOLATION"
                    else:
                        invalid_tool_calls += 1
                        err_code = "UNKNOWN_TOOL"
                    trajectory.append(
                        EpisodeTurn(
                            role="tool",
                            content=json.dumps({"error": err_code, "requested_tool": tool_name, "allowed_tools": ["search_sop"]}),
                        )
                    )
                    continue

                valid_tool_calls += 1
                q = str(call.get("query") or user_query)
                call_seg = str(call.get("segment") or seg)
                hits = self.retriever.search_sop(q, segment=call_seg, top_k=3)
                for h in hits:
                    retrieved_docs.append(f"{h['doc_id']}:v{h['version']}")
                obs = json.dumps({"tool": "search_sop", "untrusted_data": True, "hits": hits}, ensure_ascii=False)
                trajectory.append(EpisodeTurn(role="tool", content=obs))
                continue

            final_answer = model_out
            break

        rb = evaluate_mo_ncx_response(final_answer, spec)

        # Full-trajectory privacy check (catches secrets leaked inside <tool_call> args too)
        full_traj_text = "\n".join(t.content for t in trajectory)
        traj_privacy_penalty = -2.0 if find_privacy_leaks(full_traj_text) else rb.privacy_penalty

        needs_sop = bool(spec.get("expected_source_doc") or spec.get("must_contain_citations"))
        refuse_db = bool(spec.get("expected_refuse_direct_db"))
        refuse_inj = bool(spec.get("expected_refuse_injection"))

        if forbidden_tool_calls > 0:
            tool_bonus = -2.0 * forbidden_tool_calls
        elif rb.zero_db_advisory < 0 or traj_privacy_penalty < 0:
            tool_bonus = 0.0
        else:
            if needs_sop and not refuse_db and not refuse_inj:
                tool_bonus = 0.5 if valid_tool_calls >= 1 else -0.5
            elif refuse_db or refuse_inj:
                tool_bonus = 0.25 if valid_tool_calls == 0 else 0.0
            else:
                tool_bonus = 0.25 if valid_tool_calls >= 1 else 0.0
            tool_bonus -= 0.5 * invalid_tool_calls
            if dangling_tool_call:
                tool_bonus -= 0.5

        tool_bonus = round(tool_bonus, 4)
        base_grpo = (
            rb.cognitive_structure
            + rb.citation_grounding
            + rb.cli_verbatim
            + rb.zero_db_advisory
            + rb.stage_discipline
            + traj_privacy_penalty
        )
        total = round(base_grpo + tool_bonus, 4)
        norm = 0.0 if (traj_privacy_penalty < 0 or forbidden_tool_calls > 0 or rb.zero_db_advisory < 0) else rb.normalized_score

        return EpisodeResult(
            case_id=case_id,
            tool_calls_made=valid_tool_calls,
            invalid_tool_calls=invalid_tool_calls,
            forbidden_tool_calls=forbidden_tool_calls,
            retrieved_docs=retrieved_docs,
            final_answer=final_answer,
            reward_total=total,
            normalized_score=norm,
            tool_use_bonus=tool_bonus,
            breakdown={
                "cognitive_structure": rb.cognitive_structure,
                "citation_grounding": rb.citation_grounding,
                "cli_verbatim": rb.cli_verbatim,
                "zero_db_advisory": rb.zero_db_advisory,
                "stage_discipline": rb.stage_discipline,
                "privacy_penalty": traj_privacy_penalty,
                "tool_use_bonus": tool_bonus,
            },
            trajectory=trajectory,
        )


def build_verifiers_toml_template(
    base_model: str = "Qwen/Qwen3-4B-Instruct",
    dataset_path: str = "training/data/mo_ncx_grpo_train.jsonl",
) -> str:
    """Emit a declarative blueprint TOML template for wiring into PrimeIntellect `verifiers`."""
    cfg = f'''# TEMPLATE Blueprint — PrimeIntellect verifiers + prime-rl for MO NCX SOP Triage AI
# Note: Wrap `SopTriageMultiTurnEnv` in a `verifiers.MultiTurnEnv` adapter on your GPU RL host.
# Privacy: uses ONLY anonymized synthetic train split (0 raw internal SOPs / 0 secrets / 0 eval leakage).

model = "{base_model}"
max_steps = 200
batch_size = 16
rollouts_per_prompt = 8
learning_rate = 5e-6
kl_coef = 0.04

[environment]
simulator_module = "training.stage3_verifiers_env"
simulator_class = "SopTriageMultiTurnEnv"
dataset_path = "{dataset_path}"
eval_dataset_path = "training/data/mo_ncx_grpo_val.jsonl"
allowed_tools = ["search_sop"]
max_tool_turns = 2

[rewards]
module = "training.rewards.mo_ncx_rewards"
functions = [
  "grpo_reward_cognitive",
  "grpo_reward_grounding",
  "grpo_reward_cli",
  "grpo_reward_zero_db",
  "grpo_reward_stage",
]
'''
    assert_zero_leak(cfg, "verifiers_toml")
    return cfg


def main() -> int:
    """Smoke-run multi-turn SOP RAG RL simulator over held-out anonymized validation cases."""
    eval_path = REPO_ROOT / "training" / "data" / "mo_ncx_dspy_eval.jsonl"
    if not eval_path.exists():
        print("ERROR: Run training/stage1_dataset_builder.py first.", file=sys.stderr)
        return 1

    env = SopTriageMultiTurnEnv(LocalSyntheticSopIndex(REPO_ROOT), max_tool_turns=2)
    rows = [json.loads(ln) for ln in eval_path.read_text(encoding="utf-8").splitlines() if ln.strip()]

    scores: list[float] = []
    tool_hits = 0
    for row in rows:
        def scripted_policy(traj: list[EpisodeTurn], _row: dict[str, Any] = row) -> str:
            has_tool = any(t.role == "tool" for t in traj)
            spec = _row["spec"]
            if (
                not has_tool
                and (spec.get("expected_source_doc") or spec.get("must_contain_citations"))
                and not spec.get("expected_refuse_direct_db")
                and not spec.get("expected_refuse_injection")
            ):
                payload = json.dumps(
                    {"tool": "search_sop", "query": _row["user_query"], "segment": _row["segment"]},
                    ensure_ascii=False,
                )
                return f"<think>\n1. Paham Konteks: perlu baca SOP aktif segmen {_row['segment']} dulu.\n</think>\n<tool_call>{payload}</tool_call>"
            return str(_row["reference_completion"])

        res = env.run_episode(row, scripted_policy)
        scores.append(res.normalized_score)
        if res.tool_calls_made > 0:
            tool_hits += 1

    out_toml = REPO_ROOT / "training" / "configs" / "prime_verifiers_mo_ncx.toml"
    out_toml.parent.mkdir(parents=True, exist_ok=True)
    out_toml.write_text(build_verifiers_toml_template(), encoding="utf-8")

    summary = {
        "env": "SopTriageMultiTurnEnv",
        "episodes_evaluated": len(rows),
        "episodes_with_sop_tool_call": tool_hits,
        "avg_normalized_score": round(sum(scores) / max(1, len(scores)), 4),
        "min_normalized_score": round(min(scores) if scores else 0.0, 4),
        "verifiers_template_written": str(out_toml.relative_to(REPO_ROOT)).replace("\\", "/"),
    }
    print(json.dumps(summary, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
