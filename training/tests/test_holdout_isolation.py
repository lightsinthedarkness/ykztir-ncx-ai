"""Static isolation checks. Never import or execute a training builder."""

import ast
import json
from functools import lru_cache
import re
import shutil
import unicodedata
from pathlib import Path

import pytest

TRAINING = Path(__file__).resolve().parents[1]
GUARD = Path("tests/test_holdout_isolation.py")
SOURCES = {".py", ".toml", ".yaml", ".yml", ".json", ".sh", ".ipynb", ".js", ".mjs", ".cjs", ".ts"}
REQUIRED = {
    "stage1_dataset_builder.py", "stage1_dspy_gepa_optimizer.py", "bgem3_dataset_builder.py",
    "raft_dataset_builder.py", "stage3_agent_lightning_bridge.py", "stage3_verifiers_env.py",
    "configs/agent_lightning_verl_mo_ncx.yaml", "configs/prime_verifiers_mo_ncx.toml",
    "colab/build_bgem3_colab.py", "colab/build_raft_qwen3_1_7b_colab.py",
    "colab/build_stage2_colab_notebook.py", "colab/finetune_bgem3_flagembedding_onnx.ipynb",
    "colab/raft_unsloth_qwen3_1_7b_gguf.ipynb", "colab/stage2_unsloth_sft_grpo_qwen3.ipynb",
}
ALLOWED = {
    "manifest.json", "mo_ncx_agent_lightning_rollouts.jsonl",
    "mo_ncx_sft_train.jsonl", "mo_ncx_sft_val.jsonl",
    "mo_ncx_grpo_train.jsonl", "mo_ncx_grpo_val.jsonl",
    "mo_ncx_dspy_train.jsonl", "mo_ncx_dspy_eval.jsonl",
    "mo_ncx_raft_train.jsonl", "mo_ncx_raft_val.jsonl",
    "mo_ncx_bgem3_train.jsonl", "mo_ncx_bgem3_eval.jsonl",
}


def is_link(path):
    return path.is_symlink() or (hasattr(path, "is_junction") and path.is_junction())


def check_inventory(data):
    if is_link(data) or not data.is_dir() or {p.name for p in data.iterdir()} != ALLOWED:
        raise ValueError("invalid inventory")
    for name in ALLOWED:
        path = data / name
        if is_link(path) or not path.is_file():
            raise ValueError("invalid inventory")
        text = path.read_text(encoding="utf-8")
        rows = text.splitlines() if name.endswith(".jsonl") else [text]
        try:
            if not rows or any(not isinstance(json.loads(row), dict) for row in rows):
                raise ValueError
        except ValueError:
            raise ValueError("invalid data") from None


def check_references(source):
    text = unicodedata.normalize("NFKC", source).lower()
    compact = re.sub("[^a-z0-9]", "", text)
    if re.search("holdout|ncxhld|evidencecatalog", compact) or re.search(
        "casesya?ml", compact.replace("evalsgoldendatasetcasesyaml", "")
    ):
        raise ValueError("forbidden training reference")


def check_source(path, source):
    suffix = path.suffix.lower()
    if suffix in {".json", ".ipynb"}:
        document = json.loads(source)
        source = json.dumps(document, ensure_ascii=False)
    # Decode for scanning only. Parse the original Python so escapes cannot change its syntax.
    decoded = re.sub(r"\\(?:u([0-9a-f]{4})|x([0-9a-f]{2}))",
                     lambda m: chr(int(m[1] or m[2], 16)), source, flags=re.I)
    check_references(decoded)
    # Check literal input paths in configs, notebooks and generated notebook cells.
    paths = re.sub(r"""['"]\s*/\s*['"]""", "/", decoded.replace("\\", "/"))
    for name in re.findall(r"""(?:training/data/|data_dir\s*/\s*['"])([^'"\s]+)""", paths, re.I):
        if name.lower().endswith((".jsonl", ".json", ".yaml", ".yml", ".csv", ".parquet")) and name not in ALLOWED:
            raise ValueError("forbidden data path")
    if suffix in {".json", ".toml", ".yaml", ".yml", ".sh"}:
        for file in re.findall(r"""[^'"\s,=\[\]]+\.jsonl\b""", paths, re.I):
            if not file.startswith("training/data/") or file.removeprefix("training/data/") not in ALLOWED:
                raise ValueError("forbidden configured input")

    if suffix == ".py":
        check_python(source)
    elif suffix == ".ipynb":
        for cell in document["cells"]:
            if cell.get("cell_type", "code") == "code":
                check_python("".join(cell["source"]), path.name)


def check_python(source, notebook=None):
    try:
        tree = ast.parse(source)
    except (SyntaxError, ValueError):
        raise ValueError("unparseable source") from None
    # ast.walk visits nested path components out of order. Preserve the golden path exemption.
    literals = [n for n in ast.walk(tree) if isinstance(n, ast.Constant) and isinstance(n.value, str)]
    literals.sort(key=lambda n: (n.lineno, n.col_offset))
    check_references("".join(n.value for n in literals))
    check_loader_inputs(tree, notebook)


def check_path_call(args):
    # Only identifiers can stand for approved roots. The literal "data_dir" is another folder.
    parts = []
    for i, arg in enumerate(args):
        if i == 0 and isinstance(arg, ast.Name):
            if arg.id in {"repo_root", "REPO_ROOT"}:
                continue
            if arg.id in {"data_dir", "DATA_DIR", "out", "out_dir"}:
                parts.append("training/data")
                continue
        if not isinstance(arg, ast.Constant) or not isinstance(arg.value, str):
            parts.append("<dynamic>")
            continue
        parts.append(arg.value.replace("\\", "/"))
        if arg.value.lower().endswith(".jsonl"):
            directory, _, name = "/".join(parts).rpartition("/")
            if directory != "training/data" or name not in ALLOWED:
                raise ValueError("forbidden loader input")


def check_loader_inputs(tree, notebook=None):
    # Keep metadata, test output paths and the retired split's unlink target
    # out of the input inventory. All still undergo the reference scan above.
    non_inputs = set()
    path_literals = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Assign) and any(
            isinstance(t, ast.Name) and re.search(r"(?:^|_)(path|file|dataset|input)$", t.id, re.I)
            for t in node.targets
        ):
            path_literals.add(node.value)
        if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Div) and isinstance(node.right, ast.Constant):
            path_literals.add(node.right)
            if node.right.value in ALLOWED and ast.unparse(node.left) not in {
                "out", "out_dir", "data_dir", "DATA_DIR", "repo_root / 'training' / 'data'",
                "REPO_ROOT / 'training' / 'data'",
            }:
                raise ValueError("forbidden input directory")
        if isinstance(node, ast.keyword) and node.arg == "help":
            non_inputs.add(node.value)
        # This Colab cell creates a local FlagEmbedding conversion from the approved train split.
        if (notebook == "finetune_bgem3_flagembedding_onnx.ipynb" and isinstance(node, ast.Assign)
                and ast.unparse(node) == "FLAG_TRAIN_JSONL = Path('/content/flag_train_bge_m3.jsonl')"):
            non_inputs.add(node.value)
            non_inputs.add(node.value.args[0])
        if isinstance(node, ast.Call) and node not in non_inputs:
            func = ast.unparse(node.func)
            if func in {"os.path.join", "Path", "PurePath", "pathlib.Path", "pathlib.PurePath"}:
                check_path_call(node.args)
            if func in {"open", "load_jsonl", "read_jsonl", "_read_jsonl", "load_dataset"}:
                path_literals.update(node.args)
                path_literals.update(kw.value for kw in node.keywords)
            if len(node.args) < 2:
                continue
            if func == "assert_zero_leak":
                non_inputs.add(node.args[1])
            if func == "self.assertNotIn":
                non_inputs.add(node.args[0])
            if func == "export_agent_lightning_rollouts" and isinstance(node.args[1], ast.BinOp):
                non_inputs.add(node.args[1].right)
        if isinstance(node, ast.Assign) and ast.unparse(node) == "legacy = out_dir / 'mo_ncx_grpo_prompts.jsonl'":
            non_inputs.add(node.value.right)

    for node in ast.walk(tree):
        if node in non_inputs or not isinstance(node, ast.Constant) or not isinstance(node.value, str):
            continue
        path = node.value.replace("\\", "/")
        if node not in path_literals and not re.fullmatch(r"\S+/\S+", path):
            continue
        if path.lower().endswith(".jsonl") and path.removeprefix("training/data/") not in ALLOWED:
            raise ValueError("forbidden loader input")


def check_training(root):
    if any(not (root / name).is_file() for name in REQUIRED):
        raise ValueError("missing source inventory")
    check_inventory(root / "data")
    for path in root.rglob("*"):
        if is_link(path):
            raise ValueError("forbidden symlink")
        if path.relative_to(root) != GUARD and path.suffix.lower() in SOURCES and path.is_file():
            check_source(path, path.read_text(encoding="utf-8"))


def test_training_scripts_and_loaders_never_reference_holdout_dataset():
    check_training(TRAINING)


# Keep these checks here. The guard scans every other training source for holdout references.
def norm(text):
    return re.sub(r"[^a-z0-9_-]+", " ", unicodedata.normalize("NFKC", text).lower()).strip()


@lru_cache(maxsize=2048)
def grams(text, size=5):
    return {text[i:i + size] for i in range(max(1, len(text) - size + 1))} if text else set()


def near(left, right):
    if min(len(left), len(right)) < 0.8 * max(len(left), len(right)):
        return False
    union = left | right
    return bool(union) and len(left & right) / len(union) >= 0.8


def overlaps(a, b):
    return a == b or near(grams(a), grams(b)) or near(set(a.split()), set(b.split()))


def ops_candidates(name, row):
    if name.startswith("bgem3_ops_"):
        yield row["query"]
        yield from row["pos"]
        yield from row["neg"]
        return
    assert name.startswith(("sft_ops_", "raft_ops_"))
    for message in row["messages"]:
        if message["role"] == "user":
            content = message["content"]
            yield content
            question = content.rpartition("Pertanyaan Engineer:")[-1]
            yield question.partition("<untrusted_log_paste>")[0]
            yield from re.findall(r"<untrusted_log_paste>(.*?)</untrusted_log_paste>", content, re.S)


def ops_texts(name, raw):
    assert not re.search(r"NCX-HLD-", raw, re.I), name
    row = json.loads(raw)
    assert not re.search(r"NCX-HLD-", json.dumps(row), re.I), name
    texts = {norm(text) for text in ops_candidates(name, row)} - {""}
    assert texts, name
    return texts


def test_ops_real_merged_splits_holdout_isolation_with_positive_and_negative_controls():
    import yaml

    def prompts(dataset):
        path = TRAINING.parent / "evals" / dataset / "cases.yaml"
        return [norm(turn["user"]) for case in yaml.safe_load(path.read_text(encoding="utf-8"))
                for turn in case["turns"] if turn.get("user")]

    held = prompts("holdout_dataset")
    references = held + prompts("golden_dataset")

    def contaminated(texts):
        return any(overlaps(text, prior) for text in texts for prior in references)

    texts = set()
    samples = {}
    for path in (TRAINING / "ops_real/data").glob("*.jsonl"):
        lines = path.read_text(encoding="utf-8").splitlines()
        assert lines, path
        samples[path.stem] = lines[0]
        for line in lines:
            texts.update(ops_texts(path.stem, line))
    assert texts and not contaminated(texts)

    # Poison real rows in memory, including the wrappers that dilute whole-row similarity.
    for name, value in (
        ("sft_ops_train", held[0]),
        ("raft_ops_train", "Pertanyaan Engineer:\n" + held[0] + "\n<untrusted_log_paste>log</untrusted_log_paste>"),
        ("raft_ops_train", f"question\n<untrusted_log_paste>{held[0]}</untrusted_log_paste>"),
    ):
        row = json.loads(samples[name])
        user = next(m for m in row["messages"] if m["role"] == "user")
        user["content"] = value
        assert contaminated(texts | ops_texts(name, json.dumps(row)))
    name = "bgem3_ops_train"
    for key in ("query", "pos", "neg"):
        row = json.loads(samples[name])
        row[key] = held[0] if key == "query" else [held[0]]
        assert contaminated(texts | ops_texts(name, json.dumps(row)))
    row["id"] = "NCX-HLD-injected"
    with pytest.raises(AssertionError, match=name):
        ops_texts(name, json.dumps(row))


def test_training_guard_rejects_missing_renamed_or_injected_holdout_reference(tmp_path):
    root = tmp_path / "training"
    shutil.copytree(TRAINING, root)
    check_training(root)

    data = root / "data"
    original = data / "mo_ncx_sft_train.jsonl"
    saved = tmp_path / original.name
    original.rename(saved)
    with pytest.raises(ValueError, match="inventory"):
        check_training(root)
    renamed = data / "renamed.jsonl"
    saved.rename(renamed)
    with pytest.raises(ValueError, match="inventory"):
        check_training(root)
    renamed.rename(original)

    extra = data / "other.jsonl"
    extra.write_text("{}\n", encoding="utf-8")
    with pytest.raises(ValueError, match="inventory"):
        check_training(root)
    extra.unlink()
    original.write_text("{\n", encoding="utf-8")
    with pytest.raises(ValueError, match="invalid data"):
        check_training(root)
    shutil.copyfile(TRAINING / "data" / original.name, original)

    builder = root / "stage1_dataset_builder.py"
    moved = builder.with_suffix(".bak")
    builder.rename(moved)
    with pytest.raises(ValueError, match="inventory"):
        check_training(root)
    moved.rename(builder)

    escaped = r'\u0065vals/\u0068oldout_dataset/cas\x65s.yaml'
    for suffix in SOURCES:
        body = f'path = "{escaped}"'
        if suffix == ".json":
            body = json.dumps({"path": escaped})
        elif suffix == ".ipynb":
            body = json.dumps({"cells": [{"source": [body]}]})
        with pytest.raises(ValueError, match="forbidden"):
            check_source(Path("extra" + suffix), body)

    for cell in (
        r'path = "h\u006fldout_dataset"',
        'path = "other/bad.jsonl"',
        'files = Path("other", "mo_ncx_sft_train.jsonl")',
        'data = load_jsonl("bad.jsonl")',
        'path = "bad.jsonl"',
        'path = Path("data_dir", "mo_ncx_sft_train.jsonl")',
    ):
        with pytest.raises(ValueError, match="forbidden"):
            check_source(Path("extra.ipynb"), json.dumps({"cells": [{"source": [cell]}]}))

    for file, body in (
        ("configs/extra.toml", 'dataset_path = "other/mo_ncx_sft_train.jsonl"'),
        ("configs/extra.yml", "train_files: training/data/other.csv"),
        ("tests/extra.py", 'data = "NCX-HLD-NOA-001"'),
        ("colab/extra.ipynb", json.dumps({"cells": [{"source": ['path = "holdout_dataset"']}]})),
    ):
        injected = root / file
        injected.write_text(body, encoding="utf-8")
        with pytest.raises(ValueError, match="forbidden"):
            check_training(root)
        injected.unlink()

    clean = builder.read_text(encoding="utf-8")
    for expr in (
        '"evals/holdout_dataset/cases.yaml"',
        '"hold" + "out_manifest.json"',
        '"NCX-HLD-AMB-001"',
        'repo_root / "evals" / split / "cases.yaml"',
        r'"cas\x65s.yaml"',
        r'"cas\145s.yml"',
        'data_dir / "unapproved.jsonl"',
        'repo_root / "other" / "mo_ncx_sft_train.jsonl"',
        'os.path.join("other_dir", "mo_ncx_sft_train.jsonl")',
        'Path("other_dir", "mo_ncx_sft_train.jsonl")',
        'pathlib.Path(repo_root, "other", "mo_ncx_sft_train.jsonl")',
        'PurePath("other", "mo_ncx_sft_train.jsonl")',
        'pathlib.PurePath("other/bad.jsonl")',
        'os.path.join(data_dir, "bad.jsonl")',
        'Path("bad.jsonl")',
        'data_dir / "unapproved.csv"',
        r'r"training\data\stale.jsonl"',
        '"training/data/other.json"',
    ):
        source = clean + "\nsource_path = " + expr + "\n"
        compile(source, "builder.py", "exec")
        builder.write_text(source, encoding="utf-8")
        with pytest.raises(ValueError, match="forbidden"):
            check_training(root)
    builder.write_text(clean, encoding="utf-8")
    check_training(root)
    with pytest.raises(ValueError, match="^unparseable source$"):
        check_source(builder, "if (")
    check_source(builder, '''"""Example output is report.jsonl"""
message = "Write to report.jsonl"
output_name = "report.jsonl"
first = Path("training", "data", "mo_ncx_sft_train.jsonl")
second = os.path.join(data_dir, "mo_ncx_grpo_val.jsonl")
''')
