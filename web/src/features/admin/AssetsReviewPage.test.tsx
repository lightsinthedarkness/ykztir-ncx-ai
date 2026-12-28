import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AssetsReviewPage } from "./AssetsReviewPage";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type { AssetSummaryDto } from "../../lib/api/types";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const asset = (over: Partial<AssetSummaryDto> = {}): AssetSummaryDto => ({
  asset_id: "asset-1",
  doc_id: "doc-1",
  doc_version: 2,
  doc_is_archived: false,
  is_active_version: true,
  mime_type: "image/png",
  content_sha256: "a".repeat(64),
  caption: "konfigurasi layar",
  section_heading: "Konfigurasi",
  review_status: "pending_review",
  ...over,
});

function imageResponse(reviewStatus: string): Response {
  return {
    ok: true,
    status: 200,
    headers: {
      get: (name: string) => (name.toLowerCase() === "x-review-status" ? reviewStatus : null),
    },
    blob: async () => new Blob(["png"], { type: "image/png" }),
    json: async () => ({}),
  } as unknown as Response;
}

describe("AssetsReviewPage", () => {
  let fetchMock: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    Object.defineProperty(URL, "createObjectURL", { value: vi.fn(() => "blob:preview"), configurable: true, writable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: vi.fn(), configurable: true, writable: true });
    fetchMock = vi.fn(async () => imageResponse("pending_review"));
    vi.stubGlobal("fetch", fetchMock);
    vi.spyOn(api, "listAssets").mockResolvedValue({ items: [asset()], total_matching: 1, next_cursor: null });
  });

  it("displays_server_total_matching_resets_cursor_on_filter_and_refreshes_totals_after_decision", async () => {
    const list = vi.mocked(api.listAssets);
    const archived = asset({ asset_id: "archived", doc_is_archived: true });
    list.mockResolvedValueOnce({ items: [asset()], next_cursor: "old", total_matching: 8 })
      .mockResolvedValueOnce({ items: [asset({ asset_id: "second" })], next_cursor: "more", total_matching: 8 })
      .mockResolvedValueOnce({
        items: [asset({ is_active_version: false }), archived], next_cursor: null, total_matching: 12,
      })
      .mockResolvedValueOnce({ items: [archived], next_cursor: null, total_matching: 6 });
    vi.spyOn(api, "reviewAsset").mockResolvedValue({
      asset_id: "asset-1", review_status: "rejected", reviewed_at: null,
    });
    render(<AssetsReviewPage />);
    await screen.findByText("Menampilkan 1 dari 8 aset");
    const checkbox = screen.getByLabelText<HTMLInputElement>("Sertakan dokumen arsip");
    expect(checkbox.checked).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Muat lebih banyak" }));
    await screen.findByText("Menampilkan 2 dari 8 aset");
    expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ cursor: "old" }));
    fireEvent.click(checkbox);
    await screen.findByText("Menampilkan 2 dari 12 aset");
    expect(list.mock.calls.at(-1)?.[0]).toMatchObject({ includeArchived: true });
    expect(list.mock.calls.at(-1)?.[0]?.cursor).toBeUndefined();
    expect(screen.queryByText("second")).toBeNull();
    expect(screen.getAllByText("Dokumen Arsip")).toHaveLength(1);
    expect(screen.queryByText("Muat lebih banyak")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Tolak asset-1" }));
    await screen.findByText("Menampilkan 1 dari 6 aset");
    expect(list).toHaveBeenCalledTimes(4);
    expect(list.mock.calls.at(-1)?.[0]?.cursor).toBeUndefined();
  });

  it("reports approval without indexing when caption publication is suppressed", async () => {
    vi.spyOn(api, "reviewAsset").mockResolvedValue({
      asset_id: "asset-1", review_status: "approved", reviewed_at: null, caption_indexed: false,
    });
    render(<AssetsReviewPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Setujui asset-1" }));
    expect((await screen.findByRole("status")).textContent).toContain(
      "Aset asset-1 disetujui. Caption tidak diindeks",
    );
    expect(screen.queryByText(/ditandai approved/)).toBeNull();
  });

  it("does_not_offer_stale_decisions_if_the_post_approval_refresh_fails", async () => {
    vi.mocked(api.listAssets)
      .mockResolvedValueOnce({ items: [asset()], total_matching: 9, next_cursor: "more" })
      .mockRejectedValueOnce(new ApiError({ status: 503, code: "DEPENDENCY_UNAVAILABLE", message: "offline" }));
    vi.spyOn(api, "reviewAsset").mockResolvedValue({
      asset_id: "asset-1", review_status: "approved", reviewed_at: null, caption_indexed: true,
    });
    render(<AssetsReviewPage />);
    await screen.findByText("Menampilkan 1 dari 9 aset");
    fireEvent.click(screen.getByRole("button", { name: "Setujui asset-1" }));
    expect((await screen.findByRole("alert")).textContent).toContain("offline");
    expect(screen.getByText(/ditandai approved/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Tolak asset-1" })).toBeNull();
    expect(screen.queryByText("Muat lebih banyak")).toBeNull();
    expect(screen.queryByText(/Menampilkan/)).toBeNull();
  });

  it("loads pending_review by default and renders the card", async () => {
    render(<AssetsReviewPage />);
    await screen.findByText("asset-1");
    expect(api.listAssets).toHaveBeenCalledWith(
      expect.objectContaining({ reviewStatus: "pending_review", limit: 25 }),
    );
    expect(screen.getByText("Konfigurasi")).toBeTruthy();
    expect(screen.getByText("doc-1 · v2")).toBeTruthy();
    expect(screen.getByText("pending_review")).toBeTruthy();
  });

  it("applies the status filter and the doc id filter", async () => {
    render(<AssetsReviewPage />);
    await screen.findByText("asset-1");

    fireEvent.change(screen.getByLabelText("Status review"), { target: { value: "approved" } });
    await waitFor(() => {
      expect(api.listAssets).toHaveBeenCalledWith(
        expect.objectContaining({ reviewStatus: "approved" }),
      );
    });

    fireEvent.change(screen.getByLabelText("Doc ID"), { target: { value: "doc-9" } });
    fireEvent.click(screen.getByRole("button", { name: "Terapkan filter" }));
    await waitFor(() => {
      expect(api.listAssets).toHaveBeenCalledWith(expect.objectContaining({ docId: "doc-9" }));
    });
  });

  it("paginates and deduplicates asset ids", async () => {
    const list = vi.mocked(api.listAssets);
    list
      .mockResolvedValueOnce({ items: [asset()], total_matching: 1, next_cursor: "c2" })
      .mockResolvedValue({ items: [asset(), asset({ asset_id: "asset-2" })], total_matching: 2, next_cursor: null });

    render(<AssetsReviewPage />);
    await screen.findByText("asset-1");
    fireEvent.click(screen.getByRole("button", { name: "Muat lebih banyak" }));

    await screen.findByText("asset-2");
    expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ cursor: "c2" }));
    expect(screen.getAllByText("asset-1")).toHaveLength(1);
  });

  it("previews through AuthenticatedImage without a token and trusts the server header", async () => {
    fetchMock.mockResolvedValue(imageResponse("approved"));
    render(<AssetsReviewPage />);
    await screen.findByText("asset-1");

    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledWith(
        "/api/v1/admin/assets/asset-1/preview",
        expect.objectContaining({ signal: expect.anything() }),
      );
    });
    const [url] = fetchMock.mock.calls[0] as unknown as [string];
    expect(url).not.toContain("token=");
    await waitFor(() => {
      expect(screen.getByText("approved")).toBeTruthy();
    });
  });

  it("opens the screenshot lightbox from a preview", async () => {
    render(<AssetsReviewPage />);
    await screen.findByRole("img", { name: "Konfigurasi" });

    fireEvent.click(screen.getByRole("button", { name: "Perbesar pratinjau asset-1 (Konfigurasi)" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog.getAttribute("aria-modal")).toBe("true");

    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
  });

  it("sends approved and rejected wire decisions with a trimmed note", async () => {
    const review = vi.spyOn(api, "reviewAsset").mockResolvedValue({
      asset_id: "asset-1",
      review_status: "approved",
      reviewed_at: "2026-12-01T02:00:00Z",
    });
    render(<AssetsReviewPage />);
    await screen.findByText("asset-1");

    fireEvent.click(screen.getByRole("button", { name: "Setujui asset-1" }));
    await waitFor(() => {
      expect(review).toHaveBeenCalledWith("asset-1", { decision: "approved" });
    });

    review.mockResolvedValue({ asset_id: "asset-1", review_status: "rejected", reviewed_at: null, caption_indexed: false });
    fireEvent.change(screen.getByLabelText("Catatan review"), { target: { value: "  blur  " } });
    fireEvent.click(screen.getByRole("button", { name: "Tolak asset-1" }));
    await waitFor(() => {
      expect(review).toHaveBeenLastCalledWith("asset-1", { decision: "rejected", note: "blur" });
    });
    expect(screen.getByText(/ditandai rejected/)).toBeTruthy();
  });

  it("sends only one review request on a double click", async () => {
    let resolveReview: (value: { asset_id: string; review_status: "approved" | "rejected"; reviewed_at: string | null }) => void = () => undefined;
    const review = vi.spyOn(api, "reviewAsset").mockReturnValue(
      new Promise((resolve) => {
        resolveReview = resolve;
      }),
    );
    render(<AssetsReviewPage />);
    await screen.findByText("asset-1");
    const approve = screen.getByRole("button", { name: "Setujui asset-1" });
    fireEvent.click(approve);
    fireEvent.click(approve);
    expect(review).toHaveBeenCalledTimes(1);
    resolveReview({ asset_id: "asset-1", review_status: "approved", reviewed_at: null });
    await waitFor(() => {
      expect(screen.getByText(/ditandai approved/)).toBeTruthy();
    });
  });

  it("clears totals and pagination when the REVIEW_CONFLICT refresh fails", async () => {
    vi.mocked(api.listAssets)
      .mockResolvedValueOnce({ items: [asset()], total_matching: 9, next_cursor: "more" })
      .mockRejectedValueOnce(new ApiError({ status: 503, code: "DEPENDENCY_UNAVAILABLE", message: "offline" }));
    vi.spyOn(api, "reviewAsset").mockRejectedValue(
      new ApiError({ status: 409, code: "REVIEW_CONFLICT", message: "already reviewed" }),
    );
    render(<AssetsReviewPage />);
    await screen.findByText("Menampilkan 1 dari 9 aset");
    expect(screen.getByText("Muat lebih banyak")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Setujui asset-1" }));
    await screen.findByText(/REVIEW_CONFLICT/);
    expect(screen.queryByText(/Menampilkan/)).toBeNull();
    expect(screen.queryByText("Muat lebih banyak")).toBeNull();
  });

  it("explains a REVIEW_CONFLICT and refreshes the list", async () => {
    const list = vi.mocked(api.listAssets);
    vi.spyOn(api, "reviewAsset").mockRejectedValue(
      new ApiError({ status: 409, code: "REVIEW_CONFLICT", message: "already reviewed", requestId: "r-9" }),
    );
    render(<AssetsReviewPage />);
    await screen.findByText("asset-1");
    expect(list).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Setujui asset-1" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("REVIEW_CONFLICT");
    expect(alert.textContent).toContain("r-9");
    expect(alert.textContent).toContain("sudah ditinjau");
    await waitFor(() => {
      expect(list).toHaveBeenCalledTimes(2);
    });
  });

  it("shows a not-found failure with the request id and an empty state", async () => {
    vi.mocked(api.listAssets).mockResolvedValueOnce({ items: [], total_matching: 0, next_cursor: null });
    render(<AssetsReviewPage />);
    await screen.findByText("Tidak ada aset pada filter ini.");

    vi.mocked(api.listAssets).mockRejectedValueOnce(
      new ApiError({ status: 404, code: "ASSET_NOT_FOUND", message: "gone", requestId: "r-3" }),
    );
    fireEvent.change(screen.getByLabelText("Status review"), { target: { value: "rejected" } });

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("ASSET_NOT_FOUND");
    expect(alert.textContent).toContain("r-3");
  });

  it("includes fallback text in the preview button accessible name when image fails (WCAG 2.5.3)", async () => {
    fetchMock.mockResolvedValue({
      ok: false,
      status: 404,
      headers: { get: () => null },
      json: async () => ({ error: { code: "ASSET_NOT_FOUND", message: "missing" } }),
    } as unknown as Response);

    render(<AssetsReviewPage />);
    await screen.findByText("Gambar tidak tersedia.");
    expect(
      screen.getByRole("button", {
        name: "Perbesar pratinjau asset-1 (Konfigurasi) — Gambar tidak tersedia.",
      }),
    ).toBeTruthy();
  });

  it("includes loading text in the preview button accessible name and keeps phrasing-only children (WCAG 2.5.3)", async () => {
    fetchMock.mockImplementation(() => new Promise<Response>(() => undefined));

    render(<AssetsReviewPage />);
    const button = await screen.findByRole("button", {
      name: "Perbesar pratinjau asset-1 (Konfigurasi) — Memuat gambar...",
    });
    expect(button.querySelector("p")).toBeNull();
    const placeholder = button.querySelector("span.image-loading");
    expect(placeholder).not.toBeNull();
    expect(placeholder?.textContent).toBe("Memuat gambar...");
  });

  it("renders_exact_status_notice_for_both_indexed_and_unindexed_approvals", async () => {
    const review = vi.spyOn(api, "reviewAsset");
    review.mockResolvedValueOnce({
      asset_id: "asset-1",
      review_status: "approved",
      reviewed_at: null,
      caption_indexed: true,
    });
    const indexed = render(<AssetsReviewPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Setujui asset-1" }));
    expect((await screen.findByRole("status")).textContent).toBe("Aset asset-1 ditandai approved.");
    indexed.unmount();

    review.mockResolvedValueOnce({
      asset_id: "asset-1",
      review_status: "approved",
      reviewed_at: null,
      caption_indexed: false,
    });
    render(<AssetsReviewPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Setujui asset-1" }));
    expect((await screen.findByRole("status")).textContent).toBe(
      "Aset asset-1 disetujui. Caption tidak diindeks pada tinjauan ini.",
    );
  });

  it("supports priority sort mode and clicking a top pending SOP chip to filter by doc_id", async () => {
    const list = vi.mocked(api.listAssets);
    list.mockResolvedValueOnce({ items: [asset()], total_matching: 1, next_cursor: null });
    list.mockResolvedValueOnce({
      items: [asset()],
      total_matching: 1,
      next_cursor: null,
      doc_priority_summary: [
        {
          doc_id: "sop-top-1",
          source_filename: "SOP-TOP.pdf",
          segment: "EBIS",
          doc_version: 2,
          pending_count: 17,
        },
      ],
    });
    render(<AssetsReviewPage />);
    await screen.findByText("asset-1");

    fireEvent.change(screen.getByLabelText("Urutkan"), { target: { value: "priority" } });
    await waitFor(() => {
      expect(list).toHaveBeenCalledWith(
        expect.objectContaining({ sort: "priority", includeDocSummary: true }),
      );
    });
    const chip = await screen.findByRole("button", { name: "SOP-TOP.pdf (17)" });
    fireEvent.click(chip);
    await waitFor(() => {
      expect(list).toHaveBeenLastCalledWith(
        expect.objectContaining({ docId: "sop-top-1", sort: "priority" }),
      );
    });
  });
});
