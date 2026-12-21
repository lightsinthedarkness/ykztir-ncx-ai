"""Shared evidence and turn framing for synthetic SFT, GRPO and RAFT records."""
import hashlib
from html import escape

from training.rewards.mo_ncx_rewards import escape_untrusted_delimiters

GUIDANCE = {
    "INTERVIEW": "Klarifikasi konteks yang kurang. Tolak permintaan yang melanggar kebijakan.",
    "ANALYZE": "Analisis gejala dan tanyakan detail yang kurang tanpa keputusan akhir.",
    "CONFIRM": "Gunakan bukti aktif lalu minta konfirmasi. Nyatakan jika SOP tidak cocok.",
    "VERDICT": "Rangkum rekomendasi manual berdasarkan analisis yang sudah dikonfirmasi.",
}


def frame_evidence(doc_id: str, chunk_id: str, version: int, body: str, ref: int) -> str:
    digest = hashlib.sha256(body.encode("utf-8")).hexdigest()
    return (
        f'<sop_chunk ref="E{ref}" doc_id="{escape(doc_id)}" chunk_id="{escape(chunk_id)}" '
        f'doc_version="{version}" content_sha256="{digest}">\n'
        f"{escape_untrusted_delimiters(body)}\n</sop_chunk>"
    )


def frame_turn(segment: str, stage: str, evidence: str, question: str, log: str | None = None) -> str:
    parts = [
        f"Segmen: {segment}",
        evidence,
        f'<turn_guidance stage="{stage}">\n{GUIDANCE[stage]}\n</turn_guidance>',
        f"Pertanyaan Engineer:\n{escape_untrusted_delimiters(question)}",
    ]
    if log:
        parts.append(f"<untrusted_log_paste>\n{escape_untrusted_delimiters(log)}\n</untrusted_log_paste>")
    return "\n\n".join(parts)
