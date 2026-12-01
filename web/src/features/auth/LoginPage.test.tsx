import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { LoginPage } from "./LoginPage";
import { describeLoginError } from "./login-errors";
import { api } from "../../lib/api/client";
import { ApiError, type TokenResponse } from "../../lib/api/types";
import { clearSession, getAccessToken, setSession } from "../../lib/auth/store";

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

function renderLogin(initialPath = "/login") {
  return render(
    <MemoryRouter initialEntries={[initialPath]}>
      <Routes>
        <Route path="/login" element={<LoginPage />} />
        <Route path="/triage" element={<p>triage-home</p>} />
        <Route path="/admin/gaps" element={<p>gaps-home</p>} />
      </Routes>
    </MemoryRouter>,
  );
}

async function submitCredentials(username = "engineer", password = "secret") {
  fireEvent.change(screen.getByLabelText("Username"), { target: { value: username } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: password } });
  fireEvent.click(screen.getByRole("button", { name: "Masuk" }));
}

describe("LoginPage", () => {
  beforeEach(() => {
    clearSession();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    cleanup();
  });

  it("renders accessible fields, the notice and focuses the username", () => {
    renderLogin();
    expect(screen.getByRole("heading", { name: "Login Kantor" })).toBeTruthy();
    expect(screen.getByLabelText("Username")).toBeTruthy();
    expect(screen.getByLabelText("Password")).toBeTruthy();
    expect(screen.getByText(/Sesi disimpan hanya di memori browser/)).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByLabelText("Username"));
  });

  it("logs in user_kantor and lands on /triage", async () => {
    const login = vi.spyOn(api, "login").mockResolvedValue(engineer);
    renderLogin();
    await submitCredentials();

    await screen.findByText("triage-home");
    expect(login).toHaveBeenCalledWith("engineer", "secret");
    expect(getAccessToken()).toBe("access-1");
  });

  it("sends admin_sop to /triage as well (uniform redirect)", async () => {
    vi.spyOn(api, "login").mockResolvedValue(admin);
    renderLogin();
    await submitCredentials("admin", "secret");

    await screen.findByText("triage-home");
    expect(getAccessToken()).toBe("access-admin");
  });

  it("honours a safe ?next path", async () => {
    vi.spyOn(api, "login").mockResolvedValue(engineer);
    renderLogin("/login?next=/admin/gaps");
    await submitCredentials();

    await screen.findByText("gaps-home");
  });

  it("ignores an open-redirect ?next", async () => {
    vi.spyOn(api, "login").mockResolvedValue(engineer);
    renderLogin("/login?next=//evil.com");
    await submitCredentials();

    await screen.findByText("triage-home");
  });

  it("shows the generic invalid-credentials message", async () => {
    vi.spyOn(api, "login").mockRejectedValue(
      new ApiError({ status: 401, code: "INVALID_CREDENTIALS", message: "bad" }),
    );
    renderLogin();
    await submitCredentials();

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("Username atau password salah.");
    expect(getAccessToken()).toBeNull();
  });

  it("shows the lockout window from locked_until", async () => {
    vi.spyOn(api, "login").mockRejectedValue(
      new ApiError({
        status: 423,
        code: "ACCOUNT_LOCKED",
        message: "locked",
        details: { locked_until: "2026-12-01T10:00:00Z" },
      }),
    );
    renderLogin();
    await submitCredentials();

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/Akun terkunci sementara\. Coba lagi setelah /);
  });

  it("falls back when the lockout timestamp is unusable", async () => {
    vi.spyOn(api, "login").mockRejectedValue(
      new ApiError({ status: 423, code: "ACCOUNT_LOCKED", message: "locked" }),
    );
    renderLogin();
    await submitCredentials();

    expect((await screen.findByRole("alert")).textContent).toBe(
      "Akun terkunci sementara setelah percobaan login berulang.",
    );
  });

  it("shows retry_after_secs for rate limiting", async () => {
    vi.spyOn(api, "login").mockRejectedValue(
      new ApiError({
        status: 429,
        code: "RATE_LIMITED",
        message: "slow down",
        details: { retry_after_secs: 30 },
      }),
    );
    renderLogin();
    await submitCredentials();

    expect((await screen.findByRole("alert")).textContent).toContain("30 detik");
  });

  it("falls back when rate limiting has no retry window", async () => {
    vi.spyOn(api, "login").mockRejectedValue(
      new ApiError({ status: 429, code: "RATE_LIMITED", message: "slow down" }),
    );
    renderLogin();
    await submitCredentials();

    expect((await screen.findByRole("alert")).textContent).toBe(
      "Terlalu banyak percobaan login. Coba lagi nanti.",
    );
  });

  it("reports a network failure honestly", async () => {
    vi.spyOn(api, "login").mockRejectedValue(new TypeError("fetch failed"));
    renderLogin();
    await submitCredentials();

    expect((await screen.findByRole("alert")).textContent).toBe(
      "Tidak dapat menghubungi server. Periksa koneksi lalu coba lagi.",
    );
  });

  it("shows the request id for unexpected errors", async () => {
    vi.spyOn(api, "login").mockRejectedValue(
      new ApiError({
        status: 500,
        code: "INTERNAL",
        message: "internal server error",
        requestId: "req-42",
      }),
    );
    renderLogin();
    await submitCredentials();

    const text = (await screen.findByRole("alert")).textContent ?? "";
    expect(text).toContain("[INTERNAL]");
    expect(text).toContain("req-42");
  });

  it("disables the submit button while the request is pending", async () => {
    let resolveLogin: (tokens: TokenResponse) => void = () => undefined;
    vi.spyOn(api, "login").mockReturnValue(
      new Promise<TokenResponse>((resolve) => {
        resolveLogin = resolve;
      }),
    );
    renderLogin();
    await submitCredentials();

    const pending = screen.getByRole("button", { name: "Memproses..." });
    expect((pending as HTMLButtonElement).disabled).toBe(true);

    resolveLogin(engineer);
    await screen.findByText("triage-home");
  });

  it("redirects an already signed-in visitor", async () => {
    setSession(engineer, 0);
    renderLogin("/login?next=/admin/gaps");

    await screen.findByText("gaps-home");
  });
});

describe("describeLoginError", () => {
  it("returns the raw lockout value when it is not a parsable date", () => {
    const message = describeLoginError(
      new ApiError({
        status: 423,
        code: "ACCOUNT_LOCKED",
        message: "locked",
        details: { locked_until: "bukan-tanggal" },
      }),
    );
    expect(message).toContain("bukan-tanggal");
  });

  it("omits the request id when absent", () => {
    const message = describeLoginError(
      new ApiError({ status: 500, code: "INTERNAL", message: "boom" }),
    );
    expect(message).toBe("Login gagal [INTERNAL]. Coba lagi.");
  });

  it("ignores a non-string lockout value and a non-numeric retry window", () => {
    expect(
      describeLoginError(
        new ApiError({ status: 423, code: "ACCOUNT_LOCKED", message: "x", details: { locked_until: 12 } }),
      ),
    ).toBe("Akun terkunci sementara setelah percobaan login berulang.");
    expect(
      describeLoginError(
        new ApiError({ status: 429, code: "RATE_LIMITED", message: "x", details: { retry_after_secs: "30" } }),
      ),
    ).toBe("Terlalu banyak percobaan login. Coba lagi nanti.");
  });
});
