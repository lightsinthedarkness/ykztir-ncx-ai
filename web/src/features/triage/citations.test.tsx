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

  it("renders doc id, filename, segment, version, heading and short hash", () => {
    render(<CitationCardList citations={{ status: "matched", hits: [hit()] }} />);
    expect(screen.getByText("SOP HTTPS.docx")).toBeTruthy();
    expect(screen.getByText("EBIS")).toBeTruthy();
    expect(screen.getByText("v2")).toBeTruthy();
    expect(screen.getByText("Konfigurasi")).toBeTruthy();
    expect(screen.getByTitle("a".repeat(64))).toBeTruthy();
  });

  it("loads only the hit asset ids and opens the lightbox with focus restore", async () => {
    render(<CitationCardList citations={{ status: "matched", hits: [hit({ asset_ids: ["asset-1"] })] }} />);

    const thumb = await screen.findByRole("button", { name: "Buka screenshot Konfigurasi" });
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
  it("shows recorded gap metadata when available", () => {
    render(<GapBanner gap={{ gap_id: "gap-1", segment: "WIBS", occurrence_count: 3 }} />);
    expect(screen.getByText("Tidak ada SOP yang cocok")).toBeTruthy();
    expect(screen.getByText("Gap: gap-1")).toBeTruthy();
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
    expect(screen.getByText("SOP HTTPS.docx")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Salin Markdown" }));

    await screen.findByText("Tersalin");
    expect(writeText).toHaveBeenCalledWith("## Ringkasan\n\nLangkah **aman**.");

    const dialog = screen.getByRole("dialog", { name: "Handover Note" });
    fireEvent.keyDown(dialog, { key: "Escape" });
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
