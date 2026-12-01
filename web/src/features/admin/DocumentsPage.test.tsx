import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DocumentsPage } from "./DocumentsPage";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type { DocumentSummaryDto } from "../../lib/api/types";

afterEach(cleanup);

const doc = (over: Partial<DocumentSummaryDto> = {}): DocumentSummaryDto => ({
  doc_id: "doc-1",
  source_filename: "SOP HTTPS.docx",
  segment: "EBIS",
  source_type: "sop",
  active_version: 2,
  latest_ingested_version: 2,
  valid_from: "2026-12-01T00:00:00Z",
  is_archived: false,
  chunk_count: 12,
  updated_at: "2026-12-01T01:00:00Z",
  ...over,
});

describe("DocumentsPage", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.spyOn(api, "listDocuments").mockResolvedValue({ items: [doc()], next_cursor: null });
  });

  it("loads the registry with the default filters", async () => {
    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");
    expect(api.listDocuments).toHaveBeenCalledWith(
      expect.objectContaining({ includeArchived: false, limit: 25 }),
    );
    expect(screen.getByText("v2")).toBeTruthy();
    expect(screen.getByText("12")).toBeTruthy();
    expect(screen.getByText("aktif")).toBeTruthy();
  });

  it("reloads when the segment, source type or archived filter changes", async () => {
    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");

    fireEvent.change(screen.getByLabelText("Segmen", { selector: "#doc-segment" }), {
      target: { value: "RETAIL" },
    });
    await waitFor(() => {
      expect(api.listDocuments).toHaveBeenCalledWith(
        expect.objectContaining({ segment: "RETAIL" }),
      );
    });

    fireEvent.change(screen.getByLabelText("Tipe sumber"), { target: { value: "domain_pack" } });
    await waitFor(() => {
      expect(api.listDocuments).toHaveBeenCalledWith(
        expect.objectContaining({ sourceType: "domain_pack" }),
      );
    });

    fireEvent.click(screen.getByLabelText("Termasuk arsip"));
    await waitFor(() => {
      expect(api.listDocuments).toHaveBeenCalledWith(
        expect.objectContaining({ includeArchived: true }),
      );
    });
  });

  it("paginates by cursor and deduplicates doc ids", async () => {
    const list = vi.mocked(api.listDocuments);
    list
      .mockResolvedValueOnce({ items: [doc()], next_cursor: "c2" })
      .mockResolvedValue({ items: [doc(), doc({ doc_id: "doc-2", source_filename: "SOP RETAIL.docx" })], next_cursor: null });

    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");
    fireEvent.click(screen.getByRole("button", { name: "Muat lebih banyak" }));

    await screen.findByText("SOP RETAIL.docx");
    expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ cursor: "c2" }));
    expect(screen.getAllByText("SOP HTTPS.docx")).toHaveLength(1);
  });

  it("searches similar documents with title and segment", async () => {
    vi.spyOn(api, "similarDocuments").mockResolvedValue({
      items: [
        { doc_id: "doc-9", source_filename: "SOP Lama.docx", segment: "EBIS", doc_version: 1, valid_from: "2026-01-01T00:00:00Z", score: 0.812 },
      ],
    });
    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");

    fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "SOP HTTPS" } });
    fireEvent.change(screen.getByLabelText("Segmen", { selector: "#similar-segment" }), {
      target: { value: "EBIS" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Cari dokumen mirip" }));

    await screen.findByText("SOP Lama.docx");
    expect(api.similarDocuments).toHaveBeenCalledWith({ title: "SOP HTTPS", segment: "EBIS", limit: 5 });
    expect(screen.getByText(/skor 0.812/)).toBeTruthy();
  });

  it("reports a similarity failure with the request id", async () => {
    vi.spyOn(api, "similarDocuments").mockRejectedValue(
      new ApiError({ status: 400, code: "INVALID_ARGUMENT", message: "judul kosong", requestId: "r-1" }),
    );
    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");
    fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "x" } });
    fireEvent.click(screen.getByRole("button", { name: "Cari dokumen mirip" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("INVALID_ARGUMENT");
    expect(alert.textContent).toContain("r-1");
  });

  it("checks consistency and distinguishes drift from a match", async () => {
    const consistency = vi.spyOn(api, "documentConsistency");
    consistency.mockResolvedValueOnce({ doc_id: "doc-1", consistent: true, registry_version: 2, vector_version: 2 });
    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");

    fireEvent.click(screen.getByRole("button", { name: "Cek konsistensi doc-1" }));
    expect((await screen.findByRole("status")).textContent).toBe("Konsisten: registry v2 = vektor v2.");

    consistency.mockResolvedValueOnce({ doc_id: "doc-1", consistent: false, registry_version: 3, vector_version: 2 });
    fireEvent.click(screen.getByRole("button", { name: "Cek konsistensi doc-1" }));
    expect((await screen.findByText(/Drift Terdeteksi/)).textContent).toContain("registry v3 vs vektor v2");
  });


  it("shows 'belum ada' when no vector version exists yet", async () => {
    vi.spyOn(api, "documentConsistency").mockResolvedValue({
      doc_id: "doc-1",
      consistent: true,
      registry_version: 2,
      vector_version: null,
    });
    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");
    fireEvent.click(screen.getByRole("button", { name: "Cek konsistensi doc-1" }));
    expect((await screen.findByRole("status")).textContent).toBe(
      "Konsisten: registry v2 = vektor belum ada.",
    );
  });

  it("sends only one archive request on a double click and locks the dialog", async () => {
    let resolveArchive: (value: { doc_id: string; archived: boolean; points_deactivated: number }) => void = () => undefined;
    const archive = vi.spyOn(api, "archiveDocument").mockReturnValue(
      new Promise((resolve) => {
        resolveArchive = resolve;
      }),
    );
    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");
    fireEvent.click(screen.getByRole("button", { name: "Arsipkan doc-1" }));
    const confirm = screen.getByRole("button", { name: "Arsipkan sekarang" });
    fireEvent.click(confirm);
    fireEvent.click(confirm);
    expect(archive).toHaveBeenCalledTimes(1);
    expect(
      screen
        .getAllByRole("button", { name: "Mengarsipkan..." })
        .every((button) => (button as HTMLButtonElement).disabled),
    ).toBe(true);
    expect((screen.getByRole("button", { name: "Batal" }) as HTMLButtonElement).disabled).toBe(
      true,
    );

    resolveArchive({ doc_id: "doc-1", archived: true, points_deactivated: 2 });
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
  });

  it("shows an empty state when the registry has no rows", async () => {
    vi.mocked(api.listDocuments).mockResolvedValue({ items: [], next_cursor: null });
    render(<DocumentsPage />);
    expect(await screen.findByText("Tidak ada dokumen pada filter ini.")).toBeTruthy();
  });

  it("archives after an accessible confirmation and shows deactivated points", async () => {
    vi.spyOn(api, "archiveDocument").mockResolvedValue({ doc_id: "doc-1", archived: true, points_deactivated: 7 });
    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");

    fireEvent.click(screen.getByRole("button", { name: "Arsipkan doc-1" }));
    expect(screen.getByRole("dialog", { name: "Konfirmasi arsip dokumen" })).toBeTruthy();

    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
    expect(api.archiveDocument).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Arsipkan doc-1" }));
    fireEvent.click(screen.getByRole("button", { name: "Arsipkan sekarang" }));

    expect(await screen.findByText(/7 point dinonaktifkan/)).toBeTruthy();
    expect(api.archiveDocument).toHaveBeenCalledWith("doc-1");
    expect(screen.getByText("arsip")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Arsipkan doc-1" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("reports an archive failure with the request id", async () => {
    vi.spyOn(api, "archiveDocument").mockRejectedValue(
      new ApiError({ status: 404, code: "DOCUMENT_NOT_FOUND", message: "gone", requestId: "r-2" }),
    );
    render(<DocumentsPage />);
    await screen.findByText("SOP HTTPS.docx");
    fireEvent.click(screen.getByRole("button", { name: "Arsipkan doc-1" }));
    fireEvent.click(screen.getByRole("button", { name: "Arsipkan sekarang" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("DOCUMENT_NOT_FOUND");
    expect(alert.textContent).toContain("r-2");
  });
});
