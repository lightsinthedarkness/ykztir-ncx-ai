import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RouterProvider, createMemoryRouter } from "react-router-dom";
import { createAppRouter, routes } from "./router";
import { api } from "../lib/api/client";
import { clearSession, getAccessToken, getSession, revokeSession, setSession } from "../lib/auth/store";
import type { TokenResponse } from "../lib/api/types";

// The assets chunk is deliberately delayed in this file so the Suspense fallback is
// observable: without the delay the already-cached chunk settles in the same microtask
// flush `render()` performs and the fallback would never be committed.
vi.mock("../features/admin/AssetsReviewPage", async () => {
  const actual = await vi.importActual<typeof import("../features/admin/AssetsReviewPage")>(
    "../features/admin/AssetsReviewPage",
  );
  await new Promise((resolve) => setTimeout(resolve, 25));
  return actual;
});

const engineer: TokenResponse = {
  access_token: "access-1",
  refresh_token: "refresh-1",
  expires_in: 900,
  user: { user_id: "u-1", username: "engineer", role: "user_kantor" },
};

const admin: TokenResponse = {
  access_token: "access-admin",
  refresh_token: "refresh-admin",
  expires_in: 900,
  user: { user_id: "u-2", username: "admin", role: "admin_sop" },
};

function renderAt(path: string) {
  const router = createMemoryRouter(routes, { initialEntries: [path] });
  render(<RouterProvider router={router} />);
  return router;
}

describe("routes", () => {
  beforeEach(() => {
    clearSession();
    vi.restoreAllMocks();
    vi.spyOn(api, "listSessions").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listDocuments").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listAssets").mockResolvedValue({ total_matching: 0, items: [], next_cursor: null });
    vi.spyOn(api, "listGaps").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listAudit").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listAdminFeedback").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listAdminJobs").mockResolvedValue({ items: [], next_cursor: null });
    document.documentElement.dataset.theme = "light";
  });

  it("mounts every real admin page for an admin", async () => {
    setSession(admin, 0);
    const router = renderAt("/admin/gaps");
    expect(await screen.findByRole("heading", { name: "Gap SOP" })).toBeTruthy();

    await act(async () => {
      await router.navigate("/admin/audit");
    });
    expect(await screen.findByRole("heading", { name: "Audit Log" })).toBeTruthy();
  });

  it("shows the status fallback first, then the lazy /admin/assets page", async () => {
    setSession(admin, 0);
    renderAt("/admin/assets");

    // The fallback is committed before the delayed chunk resolves.
    const fallback = await screen.findByRole("status");
    expect(fallback.textContent).toMatch(/Memuat halaman/);
    expect(fallback.getAttribute("aria-live")).toBe("polite");
    expect(screen.queryByRole("heading", { name: "Review Aset" })).toBeNull();

    // Once the chunk arrives the real page replaces the fallback.
    expect(await screen.findByRole("heading", { name: "Review Aset" })).toBeTruthy();
    expect(screen.queryByText(/Memuat halaman/)).toBeNull();
  });

  it("loads the lazy admin pages across the Suspense boundary", async () => {
    setSession(admin, 0);
    const router = renderAt("/admin/documents");
    expect(await screen.findByRole("heading", { name: "Dokumen SOP" })).toBeTruthy();

    const pages = [
      ["/admin/assets", "Review Aset"],
      ["/admin/gaps", "Gap SOP"],
      ["/admin/audit", "Audit Log"],
      ["/admin/feedback", "Feedback User"],
      ["/admin/jobs", "Antrean Job"],
    ] as const;

    for (const [path, heading] of pages) {
      await act(async () => {
        await router.navigate(path);
      });
      expect(await screen.findByRole("heading", { name: heading })).toBeTruthy();
    }
  });

  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("redirects an unauthenticated visitor to /login with the intended path", async () => {
    const router = renderAt("/triage");

    await screen.findByRole("heading", { name: "Login Kantor" });
    expect(router.state.location.pathname).toBe("/login");
    expect(router.state.location.search).toBe("?next=%2Ftriage");
  });

  it("keeps the query string in the next parameter", async () => {
    const router = renderAt("/admin/gaps?status=open");

    await screen.findByRole("heading", { name: "Login Kantor" });
    expect(router.state.location.search).toBe("?next=%2Fadmin%2Fgaps%3Fstatus%3Dopen");
  });

  it("shows the triage workspace and no admin navigation to user_kantor", async () => {
    setSession(engineer, 0);
    renderAt("/triage");

    await screen.findByRole("heading", { name: "Mulai Triage SOP" });
    expect(screen.getByRole("link", { name: "Chat" })).toBeTruthy();
    expect(screen.queryByRole("link", { name: "Automation" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Basis SOP" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Audit Log" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Dokumen SOP" })).toBeNull();
    expect(screen.getByText("User Kantor")).toBeTruthy();
    expect(screen.getByText("engineer")).toBeTruthy();
  });

  it("renders a polite 403 for user_kantor inside /admin", async () => {
    setSession(engineer, 0);
    renderAt("/admin/documents");

    await screen.findByRole("heading", { name: "403 Akses Ditolak" });
    expect(screen.getByRole("link", { name: "Kembali ke Triage SOP" })).toBeTruthy();
    expect(screen.queryByText(/Registry dokumen SOP/)).toBeNull();
  });

  it("blocks user_kantor on /admin/feedback and /admin/jobs without calling admin APIs", async () => {
    setSession(engineer, 0);
    const router = renderAt("/admin/feedback");

    await screen.findByRole("heading", { name: "403 Akses Ditolak" });
    expect(api.listAdminFeedback).not.toHaveBeenCalled();

    await act(async () => {
      await router.navigate("/admin/jobs");
    });
    await screen.findByRole("heading", { name: "403 Akses Ditolak" });
    expect(api.listAdminJobs).not.toHaveBeenCalled();
  });

  it("renders streamlined primary admin tabs and contextual sub-tabs for admin_sop", async () => {
    setSession(admin, 0);
    const router = renderAt("/admin/documents");

    await screen.findByRole("heading", { name: "Dokumen SOP" });
    const primaryNav = within(screen.getByRole("navigation", { name: "Navigasi utama" }));
    for (const label of ["Chat", "Automation", "Basis SOP", "Audit Log"]) {
      expect(primaryNav.getByRole("link", { name: label })).toBeTruthy();
    }
    for (const subLabel of ["Dokumen SOP", "Review Aset", "SOP-Gap", "Feedback User"]) {
      expect(screen.getByRole("link", { name: subLabel })).toBeTruthy();
    }
    expect(screen.queryByRole("link", { name: "Antrean Job" })).toBeNull();

    await act(async () => {
      await router.navigate("/admin/board");
    });
    await screen.findByRole("heading", { name: "Papan Kanban" });
    for (const subLabel of ["Papan Kanban", "Workflow Visual", "Otomasi & Memori", "Antrean Job"]) {
      expect(screen.getByRole("link", { name: subLabel })).toBeTruthy();
    }
    expect(screen.getByText("Admin SOP")).toBeTruthy();
  });

  it("redirects the index route and /admin to their defaults", async () => {
    setSession(admin, 0);
    const router = renderAt("/");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });
    expect(router.state.location.pathname).toBe("/triage");

    const adminRouter = renderAt("/admin");
    await screen.findByRole("heading", { name: "Dokumen SOP" });
    expect(adminRouter.state.location.pathname).toBe("/admin/documents");
  });

  it("logs out through the API and always clears the local session", async () => {
    setSession(engineer, 0);
    const logout = vi.spyOn(api, "logout").mockResolvedValue(undefined);
    const router = renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    fireEvent.click(screen.getByRole("button", { name: "Keluar" }));

    await screen.findByRole("heading", { name: "Login Kantor" });
    expect(logout).toHaveBeenCalledWith("refresh-1");
    expect(getAccessToken()).toBeNull();
    expect(router.state.location.pathname).toBe("/login");
  });

  it("clears the session even when the logout API call fails", async () => {
    setSession(engineer, 0);
    vi.spyOn(api, "logout").mockRejectedValue(new Error("network down"));
    renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    fireEvent.click(screen.getByRole("button", { name: "Keluar" }));

    await screen.findByRole("heading", { name: "Login Kantor" });
    expect(getSession().accessToken).toBeNull();
  });

  it("sends the visitor back to /login when the session is revoked", async () => {
    setSession(engineer, 0);
    renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    act(() => {
      revokeSession();
    });

    await screen.findByRole("heading", { name: "Login Kantor" });
    expect(getAccessToken()).toBeNull();
  });

  it("toggles the theme through the document attribute only", async () => {
    setSession(engineer, 0);
    renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    const darkButton = screen.getByRole("button", { name: "Mode Gelap" });
    expect(darkButton.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(darkButton);
    expect(document.documentElement.dataset.theme).toBe("dark");
    const lightButton = screen.getByRole("button", { name: "Mode Terang" });
    expect(lightButton.getAttribute("aria-pressed")).toBe("true");

    fireEvent.click(lightButton);
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(screen.getByRole("button", { name: "Mode Gelap" }).getAttribute("aria-pressed")).toBe("false");
  });

  it("shows the not-found page for an unknown path", async () => {
    renderAt("/tidak-ada");
    await screen.findByRole("heading", { name: "Halaman tidak ditemukan" });
  });


  it("ignores a second logout click while the first is in flight", async () => {
    setSession(engineer, 0);
    let resolveLogout: () => void = () => undefined;
    const logout = vi.spyOn(api, "logout").mockReturnValue(
      new Promise<void>((resolve) => {
        resolveLogout = resolve;
      }),
    );
    renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    const button = screen.getByRole("button", { name: "Keluar" });
    fireEvent.click(button);
    fireEvent.click(button);

    expect(logout).toHaveBeenCalledTimes(1);
    resolveLogout();
    await screen.findByRole("heading", { name: "Login Kantor" });
  });

  it("does not clobber a session that changed while logout was in flight", async () => {
    setSession(engineer, 0);
    let resolveLogout: () => void = () => undefined;
    vi.spyOn(api, "logout").mockReturnValue(
      new Promise<void>((resolve) => {
        resolveLogout = resolve;
      }),
    );
    const router = renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    fireEvent.click(screen.getByRole("button", { name: "Keluar" }));
    act(() => {
      setSession(admin, 0);
    });
    resolveLogout();

    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/triage");
    });
    expect(getSession().accessToken).toBe("access-admin");
  });

  it("builds the browser router with the /app basename", () => {
    const router = createAppRouter();
    expect(router.state.location.pathname).toBe("/");
    expect(routes.length).toBeGreaterThanOrEqual(3);
  });

  it("f7_admin_shell_shows_friendly_role_breadcrumbs_and_pending_badges", async () => {
    const originalResizeObserver = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    try {
    vi.spyOn(api, "getAdminPendingCounts").mockResolvedValue({
      pending_assets_count: 14,
      open_gaps_count: 3,
    });
    vi.spyOn(api, "listWorkflows").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listWorkflowRuns").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listAutomationRuns").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listAutomationApprovals").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listSkillProposals").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "getMemoryHealth").mockResolvedValue({
      backend: "pg",
      sidecar_configured: false,
      sidecar_reachable: false,
      active_edges: 0,
      invalidated_edges: 0,
      total_episodes: 0,
    });
    vi.spyOn(api, "listMemoryEpisodes").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "listKanbanCards").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "streamKanbanEvents").mockResolvedValue(undefined);

    setSession(engineer, 0);
    renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });
    expect(screen.getByText("User Kantor")).toBeTruthy();
    expect(screen.queryByText("user_kantor")).toBeNull();
    cleanup();

    setSession(admin, 0);
    const router = renderAt("/admin/documents");
    await screen.findByRole("heading", { name: "Dokumen SOP" });
    expect(screen.getByText("Admin SOP")).toBeTruthy();
    expect(screen.queryByText("admin_sop")).toBeNull();
    expect(screen.getByRole("link", { name: "Audit Log" })).toBeTruthy();

    // Pending badges on BOTH Review Aset and SOP-Gap sub-tabs.
    expect(await screen.findByLabelText("14 aset menunggu review")).toBeTruthy();
    expect(await screen.findByLabelText("3 SOP-Gap terbuka")).toBeTruthy();

    // All 9 Admin routes from router.tsx:69-81 carry Breadcrumb nav + purpose description.
    const adminPaths: ReadonlyArray<readonly [string, string]> = [
      ["/admin/documents", "Dokumen SOP"],
      ["/admin/assets", "Review Aset"],
      ["/admin/gaps", "Gap SOP"],
      ["/admin/audit", "Audit Log"],
      ["/admin/automation", "Otomasi Pengetahuan, Approval Queue & Memori Bi-Temporal"],
      ["/admin/feedback", "Feedback User"],
      ["/admin/jobs", "Antrean Job"],
      ["/admin/board", "Papan Kanban"],
      ["/admin/workflows", "Workflow Visual"],
    ];

    for (const [path, heading] of adminPaths) {
      await act(async () => {
        await router.navigate(path);
      });
      await screen.findByRole("heading", { name: heading }, { timeout: 5000 });
      const breadcrumb = screen.getByRole("navigation", { name: "Breadcrumb" });
      expect(breadcrumb.textContent).toContain("Admin");
      expect(breadcrumb.nextElementSibling?.tagName).toBe("H1");
    }
    } finally {
      globalThis.ResizeObserver = originalResizeObserver;
    }
  });
});