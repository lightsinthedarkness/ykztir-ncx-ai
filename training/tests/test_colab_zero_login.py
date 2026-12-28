import ast
import json
import re
from pathlib import Path
from types import SimpleNamespace

import pytest

from training.colab import build_bgem3_colab, build_raft_qwen3_1_7b_colab, build_stage2_colab_notebook
from training.rewards.mo_ncx_rewards import assert_zero_leak


ROOT = Path(__file__).resolve().parents[2]

NOTEBOOKS = [
    ("bgem3", "eval", build_bgem3_colab.build_notebook),
    ("raft", "val", build_raft_qwen3_1_7b_colab.build_raft_notebook),
    ("sft", "val", build_stage2_colab_notebook.build_notebook),
]


@pytest.mark.parametrize("family,validation,builder", NOTEBOOKS)
def test_intro_names_default_runbook_splits(family, validation, builder):
    intro = "".join(builder()["cells"][0]["source"])
    assert "ops_real" in intro and "runbook" in intro.lower() and "anonim" in intro.lower()
    for split in ("train", validation):
        assert f"{family}_ops_{split}.jsonl" in intro
        path = ROOT / "training/ops_real/data" / f"{family}_ops_{split}.jsonl"
        assert path.read_text(encoding="utf-8").strip()


@pytest.mark.parametrize("family,validation,builder", NOTEBOOKS)
@pytest.mark.parametrize("fault", [
    "missing-runbooks", "missing-train", "missing-validation",
    "empty-train", "empty-validation", "complete",
])
def test_generated_ops_inputs(tmp_path, monkeypatch, family, validation, builder, fault):
    # Execute the generated dataset cell and merge code without a GPU. Simulate
    # successful builders even when an expected output file is missing or empty.
    base = tmp_path / "training/data"
    ops = tmp_path / "training/ops_real/data"
    base.mkdir(parents=True)
    ops.mkdir(parents=True)
    if fault != "missing-runbooks":
        (tmp_path / "knowledge/ncx-ops-runbooks").mkdir(parents=True)
    for split in ("train", validation):
        row = {"id": f"base-{split}", "messages": [], "query": f"base-{split}", "pos": [], "neg": []}
        (base / f"mo_ncx_{family}_{split}.jsonl").write_text(json.dumps(row), encoding="utf-8")
        which = "train" if split == "train" else "validation"
        if fault != f"missing-{which}":
            raw = json.dumps(dict(row, id=f"ops-{split}", query=f"ops-{split}"))
            (ops / f"{family}_ops_{split}.jsonl").write_text(
                "  \n" if fault == f"empty-{which}" else raw, encoding="utf-8"
            )
    for suffix in ("grpo_train", "grpo_val", "dspy_train", "dspy_eval"):
        (base / f"mo_ncx_{suffix}.jsonl").write_text('{"prompt": []}', encoding="utf-8")

    def summary(*args, **kwargs):
        return dict(counts={f"{family}_ops_{s}": 1 for s in ("train", validation)},
                    privacy_leaks=0, forbidden_tag_leaks=0, colab_safe=True,
                    train_count=60, eval_count=15, train_eval_overlap=0, train_val_overlap=0,
                    raft_train_count=80, raft_val_count=20, train_val_group_overlap=0,
                    bgem3_eval_pos_in_train_pos=0, bgem3_eval_pos_in_train_neg=0)

    for func in ("ops_real.build_ops_training_datasets.build_ops_datasets",
                 "stage1_dataset_builder.build_datasets", "raft_dataset_builder.build_raft_datasets",
                 "bgem3_dataset_builder.build_bgem3_datasets"):
        monkeypatch.setattr("training." + func, summary)
    monkeypatch.syspath_prepend(str(tmp_path))
    cells = ["".join(c["source"]) for c in builder()["cells"] if c["cell_type"] == "code"]
    setup = next(c for c in cells if "INCLUDE_OPS_REAL = True" in c)
    setup = setup.replace("/content/ykztir-ncx-ai", tmp_path.as_posix())
    scope = dict(SEED=42, Dataset=SimpleNamespace(from_list=list), MAX_PROMPT_LEN=20,
                 tokenizer=SimpleNamespace(apply_chat_template=lambda *a, **kw: [1]))
    if fault != "complete":
        expected = FileNotFoundError if fault.startswith("missing") else ValueError
        with pytest.raises(expected, match="ncx-ops-runbooks" if fault == "missing-runbooks" else f"{family}_ops_"):
            exec(setup, scope)
        return
    exec(setup, scope)
    if family == "bgem3":
        cell = next(c for c in cells if "def load_jsonl_many" in c)
        exec(cell[cell.index("def load_jsonl_many"):cell.index("def evaluate_retrieval")], scope)
        scope.update(BASE_MODEL="base", evaluate_retrieval=lambda model, paths: scope["load_jsonl_many"](paths))
        exec(cell[cell.index("EVAL_SOURCES ="):], scope)
        val = scope["baseline_metrics"]
        conversion = next(c for c in cells if "FLAG_TRAIN_JSONL =" in c)
        export = conversion[conversion.index("FLAG_TRAIN_JSONL ="):conversion.index("cmd =")]
        exec(export.replace("/content", tmp_path.as_posix()), scope)
        train = scope["load_jsonl_many"]([scope["FLAG_TRAIN_JSONL"]])
    else:
        loader = "def load_raft_dataset" if family == "raft" else "def load_jsonl"
        cell = next(c for c in cells if loader in c)
        trainer = "trainer =" if family == "raft" else "sft_trainer ="
        exec(cell[cell.index(loader):cell.index(trainer)], scope)
        call = next(n for n in ast.walk(ast.parse(cell)) if isinstance(n, ast.Call)
                    and ast.unparse(n.func) == "SFTTrainer")
        inputs = {kw.arg: scope[kw.value.id] for kw in call.keywords
                  if kw.arg in ("train_dataset", "eval_dataset")}
        train, val = inputs["train_dataset"], inputs["eval_dataset"]
    key = "query" if family == "bgem3" else "id"
    assert [row[key] for row in train] == ["base-train", "ops-train"]
    assert [row[key] for row in val] == [f"base-{validation}", f"ops-{validation}"]


def test_bge_comparison_export_creates_directory(tmp_path):
    cell = next("".join(c["source"]) for c in build_bgem3_colab.build_notebook()["cells"]
                if "comparison =" in "".join(c["source"]))
    metrics = {"recall_at_1": 0.1, "recall_at_5": 0.5, "mrr": 0.3}
    scope = dict(Path=Path, json=json, BASE_MODEL="base", OUTPUT_DIR="ft", EVAL_SOURCES=[],
                 baseline_metrics=metrics, evaluate_retrieval=lambda *args: metrics)
    exec(cell.replace("/content", tmp_path.as_posix()), scope)
    report = tmp_path / "exports/bgem3_eval_comparison.json"
    assert json.loads(report.read_text(encoding="utf-8")) == scope["comparison"]
    runbook = ROOT / "docs/runbooks/COLAB-BEFORE-AFTER-RUNBOOK.md"
    assert "/content/exports/bgem3_eval_comparison.json" in runbook.read_text(encoding="utf-8")


def test_all_colab_notebooks_zero_login_prompt_exports_and_ast_valid():
    pins = set()
    for name, builder, export, split in (
        ("raft_unsloth_qwen3_1_7b_gguf", build_raft_qwen3_1_7b_colab.build_raft_notebook,
         "mo-ncx-qwen3-1.7b-raft", "raft_ops_"),
        ("finetune_bgem3_flagembedding_onnx", build_bgem3_colab.build_notebook,
         "bge-m3-mo-ncx-onnx-int8", "bgem3_ops_"),
        ("stage2_unsloth_sft_grpo_qwen3", build_stage2_colab_notebook.build_notebook,
         "mo-ncx-qwen3-grpo-run2", "sft_ops_"),
    ):
        nb = builder()
        raw = json.dumps(nb, indent=2, ensure_ascii=False) + "\n"
        assert_zero_leak(raw, name)
        assert (ROOT / "training/colab" / f"{name}.ipynb").read_bytes() == raw.encode()
        cells = ["".join(c["source"]) for c in nb["cells"] if c["cell_type"] == "code"]
        for cell in cells:
            ast.parse(cell)
        assert "AUTO_MOUNT_DRIVE = False" in cells[0]
        code = "\n".join(cells)
        builder_source = __import__("inspect").getsource(builder)
        pins.add(re.search(r"""PINNED_REF\s*=\s*["']([0-9a-f]{40})""", builder_source)[1])
        assert 'userdata.get("HF_TOKEN")' in code and 'os.environ.get("HF_TOKEN")' in code
        assert f"/content/exports/{export}" in code and ".sha256" in code
        assert "INCLUDE_OPS_REAL = True" in code and split in code
        ops_files = [p for p in (ROOT / "training/ops_real/data").glob(f"{split}*.jsonl")]
        assert ops_files and sum(bool(p.read_text(encoding="utf-8").strip()) for p in ops_files) > 0
        tree = ast.parse(code)
        calls = [n for n in ast.walk(tree) if isinstance(n, ast.Call)]
        assert not any(ast.unparse(c.func).split(".")[-1] == "login" for c in calls)
        assert_guarded_drive_backup(tree, calls)
        assert 'SUBPROCESS_ENV = {key: value for key, value in os.environ.items() if key != "HF_TOKEN"}' in cells[0]
        for call in calls:
            if ast.unparse(call.func).startswith("subprocess."):
                env, = [kw.value for kw in call.keywords if kw.arg == "env"]
                assert "SUBPROCESS_ENV" in ast.unparse(env) and "os.environ" not in ast.unparse(env)
            # Only the two token readers may mention the secret in a call.
            if "hf_token" in ast.unparse(call).lower():
                assert ast.unparse(call) in {"userdata.get('HF_TOKEN')", "os.environ.get('HF_TOKEN')"}
        if split == "sft_ops_":
            assert_stage2_ops_gate(tree, calls)
    assert len(pins) == 1
    assert pins.pop() in (ROOT / "docs/runbooks/COLAB-BEFORE-AFTER-RUNBOOK.md").read_text(encoding="utf-8")


def true_branch(guard):
    return {node for statement in guard.body for node in ast.walk(statement)}


def assert_guarded_drive_backup(tree, calls):
    guard, = [n for n in ast.walk(tree) if isinstance(n, ast.If)
              and ast.unparse(n.test) == "AUTO_MOUNT_DRIVE or Path('/content/drive/MyDrive').is_dir()"]
    guarded = true_branch(guard)
    mount, = [c for c in calls if ast.unparse(c.func) == "drive.mount"]
    assert mount in guarded
    inner, = [n for n in guarded if isinstance(n, ast.If) and mount in true_branch(n)]
    assert isinstance(inner.test, ast.BoolOp) and isinstance(inner.test.op, ast.And)
    enabled, missing = inner.test.values
    assert ast.unparse(enabled) == "AUTO_MOUNT_DRIVE"
    assert isinstance(missing, ast.UnaryOp) and isinstance(missing.op, ast.Not)
    assert ast.unparse(missing.operand) == "Path('/content/drive/MyDrive').is_dir()"
    writes = [c for c in calls if "drive_dir" in ast.unparse(c)
              or "/content/drive/MyDrive/" in ast.unparse(c)]
    assert all(c in guarded for c in writes)
    names = [ast.unparse(c.func) for c in writes]
    assert names.count("shutil.copy2") == 2
    assert "drive_dir.mkdir" in names and "Path" in names and "print" in names
    skip, = guard.orelse
    assert isinstance(skip, ast.Expr) and ast.unparse(skip.value).startswith("print(")


def assert_stage2_ops_gate(tree, calls):
    guards = [n for n in ast.walk(tree) if isinstance(n, ast.If)
              and ast.unparse(n.test) == "INCLUDE_OPS_REAL"]
    build, = [c for c in calls if ast.unparse(c.func) == "build_ops_datasets"]
    gate, = [g for g in guards if build in true_branch(g)]
    assert any(isinstance(n, ast.Assert) and ast.unparse(n.test) == "ops_summary['privacy_leaks'] == 0"
               for n in gate.body)
    reader, = [n for n in gate.body if isinstance(n, ast.FunctionDef) and n.name == "require_ops_split"]
    assert ast.unparse(reader.body[0]) == "raw = path.read_text(encoding='utf-8')"
    assert ast.unparse(reader.body[-1]) == "return raw"
    for split, rows in (("train", "sft_rows"), ("val", "sft_val_rows")):
        load, = [c for c in calls if ast.unparse(c.func) == "load_jsonl"
                 and f"sft_ops_{split}" in ast.unparse(c)]
        check, = [n.value for n in gate.body if isinstance(n, ast.Expr)
                  and isinstance(n.value, ast.Call) and ast.unparse(n.value.func) == "assert_zero_leak"
                  and f"sft_ops_{split}" in ast.unparse(n)]
        assert ast.unparse(check.args[0]) == f"require_ops_split({ast.unparse(load.args[0])})"
        assert build.lineno < check.lineno < load.lineno
        assert any(isinstance(n, ast.Call) and ast.unparse(n.func) == f"{rows}.extend"
                   and n.args == [load] for g in guards for n in true_branch(g))
