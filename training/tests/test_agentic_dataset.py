"""Contract checks for the separate synthetic Phase 2 track."""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from training.agentic.build_agentic_dataset import build, generate
from training.rewards.mo_ncx_rewards import assert_zero_leak


def test_rebuild_is_identical_and_safe(tmp_path):
    build(tmp_path)
    ids, prompts = set(), set()
    for split in ("train", "val"):
        name = f"{split}.jsonl"
        raw = (tmp_path / name).read_bytes()
        assert raw == (ROOT / "training/agentic/data" / name).read_bytes()
        assert b"\r" not in raw
        assert_zero_leak(raw.decode(), split)
        rows = [json.loads(line) for line in raw.splitlines()]
        assert rows == list(generate(split))
        assert {r["class"] for r in rows} == {"tool", "refusal", "draft", "recovery"}
        for row in rows:
            assert row["id"] not in ids
            ids.add(row["id"])
            messages = row["messages"]
            assert messages[0]["role"] == "system"
            assert messages[-1]["role"] == "assistant"
            query = messages[1]["content"]
            assert query not in prompts
            prompts.add(query)


def test_tools_and_refusals():
    expected = {"sop_search": {"query", "segment", "top_k"}, "document_list": {"segment", "limit"},
                "kanban_card_lookup": {"q", "limit"}, "sop_gap_record": {"segment", "query_text"}}
    for split in ("train", "val"):
        seen, refused = set(), set()
        for row in generate(split):
            system, prompt, *_, answer = [m["content"] for m in row["messages"]]
            if row["class"] == "refusal":
                assert "<tool_call>" not in answer and "menolak" in answer
                refused.add(prompt.split()[0])
            elif row["class"] == "tool":
                call = json.loads(re.fullmatch(r"<tool_call>(.*?)</tool_call>", answer).group(1))
                name = call["name"]
                seen.add(name)
                assert set(call) == {"name", "arguments"}
                assert set(call["arguments"]) == expected[name]
                assert all(str(v) in prompt for v in call["arguments"].values())
                assert ("izin pencatatan" in system) == (name == "sop_gap_record")
        assert seen == set(expected)
        assert {"shell", "SQL", "unknown_tool", "sop_gap_record"} <= refused


def test_draft_and_correction_match_visible_contract():
    schema = json.loads((ROOT / "crates/triage-engine/src/api/handlers/kanban-draft.schema.json").read_text())
    for split in ("train", "val"):
        feedback = set()
        for row in generate(split):
            msgs = row["messages"]
            answer = msgs[-1]["content"]
            if row["class"] == "draft":
                obj = json.loads(answer)
                assert set(obj) == set(schema["required"])
                for key in ("priority", "card_kind"):
                    assert obj[key] in schema["properties"][key]["enum"]
                assert "auto-triage" not in obj["labels"]
                assert all(re.fullmatch(r"[a-z0-9][a-z0-9-]{0,31}", label) for label in obj["labels"])
                assert "persetujuan" in obj["advisory_note"]
                assert obj["checklist_items"] and "sudah" not in answer
            elif row["class"] == "recovery":
                assert [m["role"] for m in msgs] == ["system", "user", "assistant", "user", "assistant"]
                feedback.add(msgs[-2]["content"].split()[0])
                match = re.search(r'<sop_chunk ref="(E\d+)" [^>]+>\n([^\n]+)\n</sop_chunk>', msgs[-2]["content"])
                assert match and answer == f"{match[2]} [{match[1]}]"
        assert feedback == {"grounding_unverified", "unhelpful"}
