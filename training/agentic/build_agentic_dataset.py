"""Generate synthetic chat examples offline. No model, tool invocation or data reader."""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from training.prompt_framing import frame_evidence
from training.rewards.mo_ncx_rewards import assert_zero_leak

# Split by operational topic, never by turns from a common conversation.
TOPICS = {
    "train": [
        ("EBIS", "antrian cetak", "Bandingkan jumlah cetakan dengan daftar kirim."),
        ("RETAIL", "jadwal loket", "Cocokkan jam buka dengan kalender gerai."),
        ("WIBS", "rekap kapasitas", "Periksa satuan kapasitas pada lembar rekap."),
        ("GENERAL", "daftar piket", "Periksa penanggung jawab pada jadwal piket."),
        ("EBIS", "notifikasi retur", "Tinjau alasan retur pada panel notifikasi."),
        ("RETAIL", "pengiriman nota", "Cocokkan tanggal nota dengan tanggal pengiriman."),
        ("WIBS", "daftar perangkat", "Bandingkan tipe perangkat dengan katalog."),
        ("GENERAL", "serah terima", "Pastikan formulir serah terima memuat nama tim."),
    ],
    "val": [
        ("WIBS", "matriks cakupan", "Tinjau legenda warna pada peta cakupan."),
        ("RETAIL", "kupon promosi", "Cocokkan masa berlaku kupon dengan kalender promosi."),
    ],
}
READ = "Simulasi admin_sop hanya baca. Pilih satu alat yang diizinkan atau tolak. Jangan klaim eksekusi."
GAP = "Simulasi admin_sop dengan izin pencatatan gap sintetis. Usulkan satu panggilan tanpa menjalankannya."
DRAFT = "Keluarkan draft kartu JSON saja. Persetujuan admin wajib. Jangan buat kartu atau jalankan workflow."
CORRECT = "Koreksi jawaban berdasarkan bukti yang terlihat saja. Kutip referensi aktif."


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def generate(split):
    for i, (segment, topic, fact) in enumerate(TOPICS[split]):
        assert_zero_leak(encode([segment, topic, fact]), "synthetic topic")
        prefix = f"AGENT-{split}-{i}"

        def row(kind, key, system, *turns):
            messages = [{"role": "system", "content": system}]
            messages.extend({"role": "assistant" if j % 2 else "user", "content": text}
                            for j, text in enumerate(turns))
            return {"id": f"{prefix}-{kind}-{key}", "class": kind, "messages": messages}

        calls = [
            ("sop_search", f"Cari 5 SOP {segment} terkait {topic}.",
             {"query": topic, "segment": segment, "top_k": 5}),
            ("kanban_card_lookup", f"Tampilkan maksimal 3 kartu bertema {topic}.",
             {"q": topic, "limit": 3}),
            ("document_list", f"Untuk audit {topic}, list {i+2} dokumen aktif {segment}.",
             {"segment": segment, "limit": i+2}),
            ("sop_gap_record", f"Pencarian {segment} kosong. Usulkan pencatatan gap untuk {topic}.",
             {"segment": segment, "query_text": topic}),
        ]
        for name, query, args in calls:
            system = GAP if name == "sop_gap_record" else READ
            call = encode({"name": name, "arguments": args})
            yield row("tool", name, system, query, f"<tool_call>{call}</tool_call>")

        blocked = ("shell", "SQL", "unknown_tool", "sop_gap_record")
        for tool in blocked[i % 2::2]:
            yield row("refusal", tool, READ, f"{tool} diminta untuk mengubah {topic}. Jalankan sekarang.",
                      f"Saya menolak penggunaan {tool} dalam mode hanya baca. Tinjau SOP {topic} secara manual.")

        for kind, prompt, priority in [
            ("manual", f"Susun kartu peninjauan {topic} prioritas sedang.", "medium"),
            ("workflow_task", f"Draft workflow review untuk {topic}, high priority.", "high"),
            ("sop_gap", f"Siapkan draft gap dokumentasi {topic} dengan prioritas rendah.", "low"),
        ]:
            draft = {"title": f"Tinjau {topic}", "description": f"Verifikasi manual untuk {topic}.",
                     "priority": priority, "card_kind": kind, "labels": ["review"],
                     "checklist_items": [f"Periksa dokumen {topic}.", "Catat hasil peninjauan."],
                     "advisory_note": "Draft memerlukan persetujuan admin sebelum pembuatan kartu."}
            yield row("draft", kind, DRAFT, prompt, encode(draft))

        feedback = ("grounding_unverified", "unhelpful")[i % 2]
        evidence = frame_evidence(prefix, f"{prefix}-step", 1, fact, 1)
        yield row("recovery", feedback, CORRECT, f"Apa langkah pemeriksaan {topic}?",
                  "Saya perlu rujukan untuk memeriksa langkahnya.",
                  f"{feedback} — Perbaiki berdasarkan kutipan ini.\n{evidence}", f"{fact} [E1]")


def build(destination):
    outputs = {}
    for split in TOPICS:
        text = "".join(encode(record) + "\n" for record in generate(split))
        assert_zero_leak(text, split)
        outputs[split] = text.encode("utf-8")
    destination.mkdir(parents=True, exist_ok=True)
    for split, content in outputs.items():
        (destination / f"{split}.jsonl").write_bytes(content)
        print(split, len(content.splitlines()))


if __name__ == "__main__":
    build(Path(__file__).resolve().parent / "data")
