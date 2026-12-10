import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AuthenticatedImage } from "./AuthenticatedImage";
import { clearSession, revokeSession, setSession } from "../lib/auth/store";
import { activeCounts, cleanupAll } from "../lib/cleanup-registry";
import type { TokenResponse } from "../lib/api/types";

const tokens: TokenResponse = {
  access_token: "access-1",
  refresh_token: "refresh-1",
  expires_in: 900,
  user: { user_id: "user-1", username: "engineer", role: "user_kantor" },
};

interface FakeImage {
  ok?: boolean;
  status?: number;
  reviewStatus?: string | null;
  blobError?: boolean;
}

function imageResponse(options: FakeImage = {}): Response {
  return {
    ok: options.ok ?? true,
    status: options.status ?? 200,
    headers: {
      get: (name: string) =>
        name.toLowerCase() === "x-review-status" ? (options.reviewStatus ?? null) : null,
    },
    blob: async () => {
      if (options.blobError === true) {
        throw new Error("blob failed");
      }
      return new Blob(["png"], { type: "image/png" });
    },
    json: async () => ({ error: { code: "ASSET_NOT_FOUND", message: "gone" } }),
  } as unknown as Response;
}

describe("AuthenticatedImage", () => {
  let createUrl: ReturnType<typeof vi.fn>;
  let revokeUrl: ReturnType<typeof vi.fn>;
  let counter = 0;

  beforeEach(() => {
    cleanupAll();
    clearSession();
    counter = 0;
    createUrl = vi.fn(() => {
      counter += 1;
      return "blob:image-" + String(counter);
    });
    revokeUrl = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { value: createUrl, configurable: true, writable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: revokeUrl, configurable: true, writable: true });
  });

  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("fetches with the bearer header and renders the blob URL", async () => {
    setSession(tokens, 0);
    const fetchMock = vi.fn(async () => imageResponse());
    vi.stubGlobal("fetch", fetchMock);

    render(<AuthenticatedImage src="/api/v1/assets/a-1" alt="SOP HTTPS" />);

    const image = await screen.findByRole("img", { name: "SOP HTTPS" });
    expect(image.getAttribute("src")).toBe("blob:image-1");
    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe("/api/v1/assets/a-1");
    expect(url).not.toContain("token=");
    expect(new Headers(init.headers).get("Authorization")).toBe("Bearer access-1");
  });

  it("surfaces the review status header", async () => {
    const onReviewStatus = vi.fn();
    vi.stubGlobal("fetch", vi.fn(async () => imageResponse({ reviewStatus: "approved" })));

    render(
      <AuthenticatedImage
        src="/api/v1/admin/assets/a-1/preview"
        alt="preview"
        onReviewStatus={onReviewStatus}
      />,
    );

    await screen.findByRole("img", { name: "preview" });
    expect(onReviewStatus).toHaveBeenCalledWith("approved");
  });

  it("shows an error state when the asset is not available", async () => {
    const onStateChange = vi.fn();
    vi.stubGlobal("fetch", vi.fn(async () => imageResponse({ ok: false, status: 404 })));

    render(
      <AuthenticatedImage src="/api/v1/assets/missing" alt="hilang" onStateChange={onStateChange} />,
    );

    await screen.findByText("Gambar tidak tersedia.");
    expect(onStateChange).toHaveBeenCalledWith("error");
  });

  it("reports a blob failure as an error state", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => imageResponse({ blobError: true })));

    render(<AuthenticatedImage src="/api/v1/assets/a-1" alt="rusak" />);

    await screen.findByText("Gambar tidak tersedia.");
  });

  it("revokes the object URL on unmount", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => imageResponse()));
    const view = render(<AuthenticatedImage src="/api/v1/assets/a-1" alt="SOP" />);
    await screen.findByRole("img", { name: "SOP" });

    view.unmount();

    expect(revokeUrl).toHaveBeenCalledWith("blob:image-1");
  });

  it("revokes the previous URL when src changes", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => imageResponse()));
    const view = render(<AuthenticatedImage src="/api/v1/assets/a-1" alt="SOP" />);
    await screen.findByRole("img", { name: "SOP" });

    view.rerender(<AuthenticatedImage src="/api/v1/assets/a-2" alt="SOP" />);

    await waitFor(() => {
      expect(revokeUrl).toHaveBeenCalledWith("blob:image-1");
    });
    const image = await screen.findByRole("img", { name: "SOP" });
    expect(image.getAttribute("src")).toBe("blob:image-2");
  });

  it("drops the image when the session is revoked", async () => {
    setSession(tokens, 0);
    vi.stubGlobal("fetch", vi.fn(async () => imageResponse()));
    render(<AuthenticatedImage src="/api/v1/assets/a-1" alt="SOP" />);
    await screen.findByRole("img", { name: "SOP" });

    act(() => {
      revokeSession();
    });

    await screen.findByText("Gambar tidak tersedia.");
    expect(revokeUrl).toHaveBeenCalledWith("blob:image-1");
  });
});

describe("AuthenticatedImage hardening", () => {
  let createUrl: ReturnType<typeof vi.fn>;
  let revokeUrl: ReturnType<typeof vi.fn>;
  let counter = 0;

  beforeEach(() => {
    cleanupAll();
    clearSession();
    counter = 0;
    createUrl = vi.fn(() => {
      counter += 1;
      return "blob:image-" + String(counter);
    });
    revokeUrl = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { value: createUrl, configurable: true, writable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: revokeUrl, configurable: true, writable: true });
  });

  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("drops a load cancelled during blob() without leaking or calling stale callbacks", async () => {
    let resolveBlob: (blob: Blob) => void = () => undefined;
    const pendingBlob = new Promise<Blob>((resolve) => {
      resolveBlob = resolve;
    });
    const fetchMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      headers: { get: () => "approved" },
      blob: () => pendingBlob,
      json: async () => ({}),
    }) as unknown as Response);
    vi.stubGlobal("fetch", fetchMock);
    const onReviewStatus = vi.fn();

    const view = render(
      <AuthenticatedImage src="/api/v1/assets/a-1" alt="x" onReviewStatus={onReviewStatus} />,
    );
    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalled();
    });
    view.unmount();
    resolveBlob(new Blob(["png"]));

    await waitFor(() => {
      expect(activeCounts()).toEqual({ controllers: 0, blobUrls: 0 });
    });
    expect(onReviewStatus).not.toHaveBeenCalled();
    expect(createUrl).not.toHaveBeenCalled();
  });

  it("does not refetch when only the callbacks change", async () => {
    const fetchMock = vi.fn(async () => imageResponse());
    vi.stubGlobal("fetch", fetchMock);
    const view = render(
      <AuthenticatedImage src="/api/v1/assets/a-1" alt="SOP" onStateChange={() => undefined} />,
    );
    await screen.findByRole("img", { name: "SOP" });

    view.rerender(
      <AuthenticatedImage src="/api/v1/assets/a-1" alt="SOP" onStateChange={() => undefined} />,
    );
    await waitFor(() => {
      expect(activeCounts().controllers).toBe(0);
    });

    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("keeps create and revoke balanced across rapid src switches", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => imageResponse()));
    const view = render(<AuthenticatedImage src="/api/v1/assets/a-1" alt="SOP" />);
    expect((await screen.findByRole("img", { name: "SOP" })).getAttribute("src")).toBe(
      "blob:image-1",
    );

    view.rerender(<AuthenticatedImage src="/api/v1/assets/a-2" alt="SOP" />);
    expect((await screen.findByRole("img", { name: "SOP" })).getAttribute("src")).toBe(
      "blob:image-2",
    );

    view.rerender(<AuthenticatedImage src="/api/v1/assets/a-3" alt="SOP" />);
    expect((await screen.findByRole("img", { name: "SOP" })).getAttribute("src")).toBe(
      "blob:image-3",
    );
    expect(activeCounts().blobUrls).toBe(1);

    view.unmount();
    await waitFor(() => {
      expect(activeCounts().blobUrls).toBe(0);
    });
    expect(revokeUrl).toHaveBeenCalledTimes(createUrl.mock.calls.length);
  });

  it("renders phrasing <span> placeholders and marks loading text aria-hidden", async () => {
    let resolveFetch: (response: Response) => void = () => undefined;
    vi.stubGlobal(
      "fetch",
      vi.fn(
        () =>
          new Promise<Response>((resolve) => {
            resolveFetch = resolve;
          }),
      ),
    );

    const { container } = render(<AuthenticatedImage src="/api/v1/assets/a-1" alt="SOP" />);
    const loadingEl = screen.getByText("Memuat gambar...");
    expect(loadingEl.tagName).toBe("SPAN");
    expect(loadingEl.getAttribute("aria-hidden")).toBe("true");
    expect(container.querySelector("p")).toBeNull();

    resolveFetch(imageResponse({ ok: false, status: 404 }));
    const errorEl = await screen.findByText("Gambar tidak tersedia.");
    expect(errorEl.tagName).toBe("SPAN");
    expect(errorEl.getAttribute("role")).toBe("img");
    expect(errorEl.getAttribute("aria-label")).toBe("SOP");
    expect(container.querySelector("p")).toBeNull();
  });

  it("defers fetching until IntersectionObserver reports intersection (rootMargin 200px)", async () => {
    const observe = vi.fn();
    const disconnect = vi.fn();
    let capturedCallback: IntersectionObserverCallback | null = null;
    let capturedOptions: IntersectionObserverInit | undefined;

    class MockIntersectionObserver {
      constructor(cb: IntersectionObserverCallback, options?: IntersectionObserverInit) {
        capturedCallback = cb;
        capturedOptions = options;
      }
      observe = observe;
      disconnect = disconnect;
      unobserve = vi.fn();
      takeRecords = vi.fn(() => []);
      root = null;
      rootMargin = "200px";
      thresholds = [0];
    }

    vi.stubGlobal("IntersectionObserver", MockIntersectionObserver);
    const fetchMock = vi.fn(async () => imageResponse());
    vi.stubGlobal("fetch", fetchMock);

    render(<AuthenticatedImage src="/api/v1/admin/assets/a-1/preview" alt="Lazy SOP" />);

    expect(observe).toHaveBeenCalledTimes(1);
    expect(capturedOptions).toEqual({ rootMargin: "200px" });
    expect(fetchMock).not.toHaveBeenCalled();

    // Non-intersecting callback must not trigger fetch
    act(() => {
      capturedCallback?.(
        [{ isIntersecting: false } as IntersectionObserverEntry],
        {} as IntersectionObserver,
      );
    });
    expect(fetchMock).not.toHaveBeenCalled();

    // Intersecting callback triggers fetch and disconnects observer
    act(() => {
      capturedCallback?.(
        [{ isIntersecting: true } as IntersectionObserverEntry],
        {} as IntersectionObserver,
      );
    });

    const image = await screen.findByRole("img", { name: "Lazy SOP" });
    expect(image.getAttribute("src")).toBe("blob:image-1");
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(disconnect).toHaveBeenCalled();
  });

  it("disconnects IntersectionObserver on unmount without fetching off-screen images", () => {
    const observe = vi.fn();
    const disconnect = vi.fn();

    class MockIntersectionObserver {
      observe = observe;
      disconnect = disconnect;
      unobserve = vi.fn();
      takeRecords = vi.fn(() => []);
      root = null;
      rootMargin = "200px";
      thresholds = [0];
    }

    vi.stubGlobal("IntersectionObserver", MockIntersectionObserver);
    const fetchMock = vi.fn(async () => imageResponse());
    vi.stubGlobal("fetch", fetchMock);

    const view = render(<AuthenticatedImage src="/api/v1/admin/assets/a-2/preview" alt="Offscreen" />);
    expect(observe).toHaveBeenCalledTimes(1);
    view.unmount();

    expect(disconnect).toHaveBeenCalledTimes(1);
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

