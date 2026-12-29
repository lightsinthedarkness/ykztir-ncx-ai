import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CitationCardList } from "./CitationCardList";
import { GapBanner } from "./GapBanner";
import { HandoverModal } from "./HandoverModal";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type { CitationHit } from "../../lib/api/types";

afterEach(cleanup);

const hit = (over: Partial<CitationHit> = {}): CitationHit => ({
  doc_id: "doc-abcdefghijklmnop",
  source_filename: "SOP HTTPS.docx",
  segment: "EBIS",
  doc_version: 2,
  section_heading: "Konfigurasi",
  content_sha256: "a".repeat(64),
  asset_ids: [],
  ...over,
});

function imageResponse(): Response {
  return {
    ok: true,
    status: 200,
    headers: { get: () => null },
    blob: async () => new Blob(["png"], { type: "image/png" }),
    json: async () => ({}),
  } as unknown as Response;
}

describe("CitationCardList", () => {
  let revokeUrl: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    vi.stubGlobal("fetch", vi.fn(async () => imageResponse()));
    Object.defineProperty(URL, "createObjectURL", { value: vi.fn(() => "blob:shot-1"), configurable: true, writable: true });
    revokeUrl = vi.fn();
    Object.defineProperty(URL, "revokeObjectURL", { value: revokeUrl, configurable: true, writable: true });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("renders a collapsed summary and groups duplicate (doc_id, doc_version) hits into one card", () => {
    const { container } = render(
      <CitationCardList
        citations={{
          status: "matched",
          hits: [
            hit({ section_heading: "Slide 12", asset_ids: ["asset-1", "asset-2"] }),
            hit({ section_heading: "Slide 13", asset_ids: ["asset-2", "asset-3"] }),
            hit({ section_heading: "Slide 12", asset_ids: [] }),
            hit({ section_heading: "Slide 14", asset_ids: [] }),
            hit({ section_heading: "Slide 34", asset_ids: [] }),
            hit({
              doc_id: "doc-second-99999999",
              source_filename: "SOP Billing.pdf",
              segment: "WIBS",
              doc_version: 1,
              section_heading: "Konfigurasi",
              content_sha256: "b".repeat(64),
              asset_ids: [],
            }),
          ],
        }}
      />,
    );

    const details = container.querySelector("details");
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);

    const summary = screen.getByText("Sumber SOP (2 dokumen · 6 referensi)");
    fireEvent.click(summary);
    expect(details?.open).toBe(true);

    const list = screen.getByRole("list", { name: "Sitasi SOP" });
    expect(list.querySelectorAll(":scope > li")).toHaveLength(2);

    expect(screen.getAllByText("SOP HTTPS.docx").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("EBIS").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("v2").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("Slide 12, 13, 14, 34")).toBeTruthy();
    const techSummary = screen.getAllByText("Detail Teknis / Audit")[0]!;
    fireEvent.click(techSummary);
    expect(screen.getByTitle("a".repeat(64))).toBeTruthy();
    expect(screen.getAllByRole("button", { name: /Buka screenshot/ })).toHaveLength(3);

    expect(screen.getAllByText("SOP Billing.pdf").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("WIBS").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("v1").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("Konfigurasi")).toBeTruthy();
  });

  it("keeps different versions of the same doc_id as separate cards", () => {
    render(
      <CitationCardList
        citations={{
          status: "matched",
          hits: [
            hit({ doc_version: 1, section_heading: "Bab 1" }),
            hit({ doc_version: 2, section_heading: "Bab 2" }),
          ],
        }}
      />,
    );
    fireEvent.click(screen.getByText("Sumber SOP (2 dokumen · 2 referensi)"));
    expect(screen.getAllByText("v1").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("v2").length).toBeGreaterThanOrEqual(1);
  });

  it("loads only the hit asset ids and opens the lightbox with focus restore", async () => {
    render(<CitationCardList citations={{ status: "matched", hits: [hit({ asset_ids: ["asset-1"] })] }} />);

    fireEvent.click(screen.getByText("Sumber SOP (1 dokumen · 1 referensi)"));
    const thumb = await screen.findByRole("button", { name: /Buka screenshot Konfigurasi \(1\/1\)/ });
    fireEvent.click(thumb);

    const dialog = await screen.findByRole("dialog");
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(screen.getByRole("button", { name: "Tutup" })).toBeTruthy();

    fireEvent.keyDown(dialog, { key: "Escape" });

    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
    expect(document.activeElement).toBe(thumb);
    expect(vi.mocked(fetch)).toHaveBeenCalledWith(
      "/api/v1/assets/asset-1",
      expect.objectContaining({ signal: expect.anything() }),
    );
  });

  it("delegates a no-match status to the GapBanner", () => {
    render(<CitationCardList citations={{ status: "no_sop_match", hits: [] }} />);
    expect(screen.getByRole("status", { name: "SOP-Gap" })).toBeTruthy();
  });
});

describe("GapBanner", () => {
  it("renders the gap id in monospace", () => {
    render(<GapBanner gap={{ gap_id: "gap-9", segment: "EBIS", occurrence_count: 1 }} />);
    expect(screen.getByText("gap-9")).toBeTruthy();
  });

  it("shows recorded gap metadata when available", () => {
    render(<GapBanner gap={{ gap_id: "gap-1", segment: "WIBS", occurrence_count: 3 }} />);
    expect(screen.getByText("Tidak ada SOP yang cocok")).toBeTruthy();
    const gapId = screen.getByText("gap-1");
    expect(gapId.closest("p")?.textContent).toContain("Gap:");
    expect(screen.getByText("Segmen: WIBS")).toBeTruthy();
    expect(screen.getByText("Kemunculan: 3")).toBeTruthy();
  });

  it("omits metadata when the gap is unknown", () => {
    render(<GapBanner />);
    expect(screen.queryByText(/Gap:/)).toBeNull();
  });
});

describe("HandoverModal", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it.each([
    ["null", { citations: null }],
    ["omitted", {}],
    ["an object", { citations: { hits: [hit()] } }],
  ] as const)("renders the handover without cards when citations are %s", async (_, fields) => {
    const response = Response.json({ handover_id: "h-1", markdown: "## Ringkasan", ...fields });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(response));
    render(<HandoverModal sessionId="s-1" onClose={vi.fn()} />);

    expect(await screen.findByRole("heading", { name: "Ringkasan" })).toBeTruthy();
    expect(screen.queryByText(/^Sumber SOP \(/)).toBeNull();
    expect(screen.queryByLabelText("Ringkasan verifikasi SOP")).toBeNull();
  });

  it("renders safe markdown, approved citations and copies the raw markdown", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    vi.spyOn(api, "createHandover").mockResolvedValue({
      handover_id: "h-1",
      markdown: "## Ringkasan\n\nLangkah **aman**.",
      citations: [hit()],
    });
    const onClose = vi.fn();

    render(<HandoverModal sessionId="s-1" onClose={onClose} />);

    expect(await screen.findByRole("heading", { name: "Ringkasan" })).toBeTruthy();
    expect(screen.getByText("Sumber SOP (1 dokumen · 1 referensi)")).toBeTruthy();
    expect(screen.getByLabelText("Ringkasan verifikasi SOP")).toBeTruthy();
    expect(screen.getAllByText("SOP HTTPS.docx").length).toBeGreaterThanOrEqual(1);
    fireEvent.click(screen.getByRole("button", { name: "Salin Markdown" }));

    await screen.findByText("Tersalin");
    expect(writeText).toHaveBeenCalledWith("## Ringkasan\n\nLangkah **aman**.");

    const dialog = screen.getByRole("dialog", { name: "Handover Note" });
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("lets the nested lightbox consume Escape first and restores focus", async () => {
    vi.spyOn(api, "createHandover").mockResolvedValue({
      handover_id: "h-1",
      markdown: "## Ringkasan",
      citations: [hit({ asset_ids: ["asset-1"] })],
    });
    Object.defineProperty(URL, "createObjectURL", { value: vi.fn(() => "blob:shot"), configurable: true, writable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: vi.fn(), configurable: true, writable: true });
    vi.stubGlobal("fetch", vi.fn(async () => ({
      ok: true,
      status: 200,
      headers: { get: () => null },
      blob: async () => new Blob(["png"], { type: "image/png" }),
      json: async () => ({}),
    }) as unknown as Response));
    const onClose = vi.fn();
    render(<HandoverModal sessionId="s-1" onClose={onClose} />);
    await screen.findByRole("heading", { name: "Ringkasan" });

    fireEvent.click(screen.getByText("Sumber SOP (1 dokumen · 1 referensi)"));
    const thumb = await screen.findByRole("button", { name: /Buka screenshot Konfigurasi/ });
    fireEvent.click(thumb);
    await screen.findByRole("dialog", { name: /Konfigurasi/ });

    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => {
      expect(screen.getByRole("dialog", { name: "Handover Note" })).toBeTruthy();
    });
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("reports a conflict with the request id", async () => {
    vi.spyOn(api, "createHandover").mockRejectedValue(
      new ApiError({
        status: 409,
        code: "STAGE_CONFLICT",
        message: "a handover note is only available at VERDICT",
        requestId: "r-5",
      }),
    );
    render(<HandoverModal sessionId="s-1" onClose={vi.fn()} />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("STAGE_CONFLICT");
    expect(alert.textContent).toContain("r-5");
  });

  it("focuses the close button on open", async () => {
    vi.spyOn(api, "createHandover").mockResolvedValue({
      handover_id: "h-1",
      markdown: "## X",
      citations: [],
    });
    render(<HandoverModal sessionId="s-1" onClose={vi.fn()} />);
    await screen.findByRole("heading", { name: "X" });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Tutup" }));
  });
});

describe("F7 Citation verification pills and collapsible technical hashes", () => {
  it("f7_citations_show_compact_pills_and_collapse_technical_hashes", () => {
    const sample = hit({ doc_id: "doc-secret-hash-id", content_sha256: "f".repeat(64) });

    // 1. Streaming preview: NEVER shows Terverifikasi.
    const { rerender, container } = render(
      <CitationCardList citations={{ status: "matched", hits: [sample], grounding_status: "verified" }} streamingPreview />,
    );
    expect(screen.queryByText("Terverifikasi")).toBeNull();
    expect(screen.getByText(/Referensi SOP · Memverifikasi/)).toBeTruthy();

    // 2. Affirmative verified on final reply: shows Terverifikasi pill directly & collapses hashes.
    rerender(
      <CitationCardList citations={{ status: "matched", hits: [sample], grounding_status: "verified" }} />,
    );
    expect(screen.getByText("Terverifikasi")).toBeTruthy();
    expect(screen.getAllByText("SOP HTTPS.docx").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("v2").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("EBIS").length).toBeGreaterThanOrEqual(1);

    const outerDetails = container.querySelector("details");
    expect(outerDetails).not.toBeNull();
    fireEvent.click(screen.getByText("Sumber SOP (1 dokumen · 1 referensi)"));
    const techSummary = screen.getByText("Detail Teknis / Audit");
    const techDetails = techSummary.closest("details");
    expect(techDetails).not.toBeNull();
    expect(techDetails?.open).toBe(false);
    fireEvent.click(techSummary);
    expect(techDetails?.open).toBe(true);
    expect(screen.getByTitle("f".repeat(64))).toBeTruthy();

    // 3. Clean skipped verifier (not_evaluated): neutral Referensi SOP, NEVER Terverifikasi.
    rerender(
      <CitationCardList citations={{ status: "matched", hits: [sample], grounding_status: "not_evaluated" }} />,
    );
    expect(screen.queryByText("Terverifikasi")).toBeNull();
    expect(screen.getByText("Referensi SOP")).toBeTruthy();

    // 4. Skipped-plus-rejection / fallback / unverified (identical on SSE done & reload).
    rerender(
      <CitationCardList citations={{ status: "matched", hits: [sample], grounding_status: "unverified" }} />,
    );
    expect(screen.queryByText("Terverifikasi")).toBeNull();
    expect(screen.queryByText("Referensi SOP")).toBeNull();
    expect(screen.getByText("Perlu tinjauan manual")).toBeTruthy();

    // 5. Late GROUNDING_UNVERIFIED notice after citations overrides even verified status.
    rerender(
      <CitationCardList citations={{ status: "matched", hits: [sample], grounding_status: "verified" }} unverifiedNotice />,
    );
    expect(screen.queryByText("Terverifikasi")).toBeNull();
    expect(screen.getByText("Perlu tinjauan manual")).toBeTruthy();

    // 6. Aborted / partial turn: NEVER Terverifikasi, neutral state.
    rerender(
      <CitationCardList citations={{ status: "matched", hits: [sample], grounding_status: "verified" }} partial />,
    );
    expect(screen.queryByText("Terverifikasi")).toBeNull();
    expect(screen.getByText("Referensi SOP")).toBeTruthy();

    // 7. Legacy reload absent grounding_status: neutral Referensi SOP.
    rerender(<CitationCardList citations={{ status: "matched", hits: [sample] }} />);
    expect(screen.queryByText("Terverifikasi")).toBeNull();
    expect(screen.getByText("Referensi SOP")).toBeTruthy();
  });
});
