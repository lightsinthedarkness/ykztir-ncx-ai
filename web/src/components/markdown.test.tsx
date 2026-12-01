import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CodeBlock } from "./CodeBlock";
import { ADVISORY_TEXT, copyText } from "../lib/clipboard";
import { SafeMarkdown } from "./SafeMarkdown";
import { safeUrlTransform } from "../lib/url/safe-url";
import { ScreenshotLightbox } from "./ScreenshotLightbox";

const imageResponse = {
  ok: false,
  status: 404,
  headers: { get: () => null },
  json: async () => ({ error: { code: "ASSET_NOT_FOUND", message: "gone" } }),
} as unknown as Response;

beforeEach(() => {
  vi.stubGlobal("fetch", vi.fn(async () => imageResponse));
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("CodeBlock", () => {
  it("labels the language, offers Copy and always shows the advisory banner", () => {
    render(<CodeBlock code="SELECT 1;" language="sql" />);
    expect(screen.getByText("sql")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Salin" })).toBeTruthy();
    expect(screen.getByText(ADVISORY_TEXT)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /jalankan|eksekusi|run/i })).toBeNull();
  });

  it("copies through the Clipboard API and reports Tersalin", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<CodeBlock code="SELECT 1;" language="sql" />);

    fireEvent.click(screen.getByRole("button", { name: "Salin" }));

    await screen.findByText("Tersalin");
    expect(writeText).toHaveBeenCalledWith("SELECT 1;");
  });

  it("falls back to a .sr-only textarea when the Clipboard API is unavailable", async () => {
    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
    const execCommand = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { value: execCommand, configurable: true });
    render(<CodeBlock code="SBL-DAT-00225" language="text" />);

    fireEvent.click(screen.getByRole("button", { name: "Salin" }));

    await screen.findByText("Tersalin");
    expect(execCommand).toHaveBeenCalledWith("copy");
  });

  it("returns false when neither path can copy", async () => {
    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
    Object.defineProperty(document, "execCommand", { value: () => false, configurable: true });
    await expect(copyText("x")).resolves.toBe(false);
  });
});


describe("clipboard fallbacks", () => {
  it("falls through when clipboard.writeText rejects and execCommand throws", async () => {
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: vi.fn().mockRejectedValue(new Error("denied")) },
      configurable: true,
    });
    Object.defineProperty(document, "execCommand", {
      value: () => {
        throw new Error("unsupported");
      },
      configurable: true,
    });
    await expect(copyText("x")).resolves.toBe(false);
  });

  it("returns false when no copy mechanism exists", async () => {
    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
    Object.defineProperty(document, "execCommand", { value: undefined, configurable: true });
    await expect(copyText("x")).resolves.toBe(false);
  });

  it("returns false outside a navigator environment", async () => {
    vi.stubGlobal("navigator", undefined);
    await expect(copyText("x")).resolves.toBe(false);
  });
});

describe("SafeMarkdown", () => {
  it("never renders script, iframe or event-handler HTML", () => {
    render(
      <SafeMarkdown
        markdown={"<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>\n\n<iframe src=\"javascript:alert(1)\"></iframe>"}
      />,
    );
    expect(document.querySelector("script")).toBeNull();
    expect(document.querySelector("iframe")).toBeNull();
    expect(screen.queryByRole("img")).toBeNull();
    // Raw HTML is escaped to text, never parsed into DOM nodes.
    expect(screen.getByText(/<img src=x onerror=alert\(1\)>/)).toBeTruthy();
    expect(document.querySelectorAll("script, iframe, img")).toHaveLength(0);
  });

  it("rejects javascript:, data:, protocol-relative and backslash links", () => {
    render(
      <SafeMarkdown
        markdown={"[a](javascript:alert(1)) [b](data:text/html,x) [c](//evil.com/x) [d](/app/triage)"}
      />,
    );
    expect(screen.queryByRole("link", { name: "a" })).toBeNull();
    expect(screen.queryByRole("link", { name: "b" })).toBeNull();
    expect(screen.queryByRole("link", { name: "c" })).toBeNull();
    const relative = screen.getByRole("link", { name: "d" });
    expect(relative.getAttribute("href")).toBe("/app/triage");
    expect(relative.getAttribute("target")).toBeNull();
  });

  it("normalises an upper-case scheme and still opens it safely", () => {
    render(<SafeMarkdown markdown={"[palsu](HTTPS://evil.test/phish)"} />);
    const link = screen.getByRole("link", { name: "palsu" });
    expect(link.getAttribute("href")).toBe("https://evil.test/phish");
    expect(link.getAttribute("target")).toBe("_blank");
    expect(link.getAttribute("rel")).toBe("noopener noreferrer");
  });

  it("never renders external markdown images", () => {
    render(<SafeMarkdown markdown={"![pixel](https://evil.test/leak.png)"} />);
    expect(document.querySelectorAll("img")).toHaveLength(0);
    expect(screen.getByText("pixel")).toBeTruthy();
  });

  it("opens external links in a new tab with noopener", () => {
    render(<SafeMarkdown markdown={"[portal](https://portal.example/x)"} />);
    const link = screen.getByRole("link", { name: "portal" });
    expect(link.getAttribute("href")).toBe("https://portal.example/x");
    expect(link.getAttribute("target")).toBe("_blank");
    expect(link.getAttribute("rel")).toBe("noopener noreferrer");
  });

  it("keeps inline code light but renders fenced blocks with Copy and advisory", () => {
    const inline = render(<SafeMarkdown markdown={"\u0060ORA-01017\u0060"} />);
    expect(inline.container.querySelector("code")?.textContent).toBe("ORA-01017");
    expect(screen.queryByRole("button", { name: "Salin" })).toBeNull();
    inline.unmount();

    render(<SafeMarkdown markdown={"\u0060\u0060\u0060sql\nSELECT 1;\n\u0060\u0060\u0060"} />);
    expect(screen.getByRole("button", { name: "Salin" })).toBeTruthy();
    expect(screen.getByText(ADVISORY_TEXT)).toBeTruthy();
    expect(screen.getByText("sql")).toBeTruthy();
  });

  it("treats an unlabelled multi-line fence as a block", () => {
    render(<SafeMarkdown markdown={"\u0060\u0060\u0060\nA\nB\n\u0060\u0060\u0060"} />);
    expect(screen.getByRole("button", { name: "Salin" })).toBeTruthy();
    expect(screen.getByText("text")).toBeTruthy();
  });

  it("accepts an extra class name", () => {
    const view = render(<SafeMarkdown markdown="teks" className="extra" />);
    expect(view.container.querySelector(".extra")).not.toBeNull();
  });

  it("exposes the URL allowlist helper", () => {
    expect(safeUrlTransform("https://x.test/a")).toBe("https://x.test/a");
    expect(safeUrlTransform("http://x.test/a")).toBe("http://x.test/a");
    expect(safeUrlTransform("/app/triage")).toBe("/app/triage");
    expect(safeUrlTransform("#bagian")).toBe("#bagian");
    expect(safeUrlTransform("javascript:alert(1)")).toBe("");
    expect(safeUrlTransform("data:text/html,x")).toBe("");
    expect(safeUrlTransform("vbscript:x")).toBe("");
    expect(safeUrlTransform("//evil.test")).toBe("");
    expect(safeUrlTransform("/app/x\\y")).toBe("");
    expect(safeUrlTransform("/app/x\n")).toBe("");
    expect(safeUrlTransform("HTTPS://evil.test/phish")).toBe("https://evil.test/phish");
    expect(safeUrlTransform("https://user:pass@evil.test")).toBe("");
    expect(safeUrlTransform("https://")).toBe("");
    expect(safeUrlTransform("https://evil.test/a b")).toBe("");
    expect(safeUrlTransform("/app/../../etc/passwd")).toBe("");
    expect(safeUrlTransform("/app/triage?x=1#y")).toBe("/app/triage?x=1#y");
  });
});

describe("ScreenshotLightbox", () => {
  it("focuses the close button, closes on Escape and on backdrop click", () => {
    const onClose = vi.fn();
    render(
      <ScreenshotLightbox src="/api/v1/assets/a-1" alt="SOP" caption="SOP — Konfigurasi" onClose={onClose} />,
    );

    const dialog = screen.getByRole("dialog", { name: "SOP — Konfigurasi" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Tutup" }));

    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("presentation"));
    expect(onClose).toHaveBeenCalledTimes(2);

    fireEvent.click(dialog);
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("traps Tab inside the dialog", () => {
    render(
      <ScreenshotLightbox src="/api/v1/assets/a-1" alt="SOP" caption="SOP" onClose={vi.fn()} />,
    );
    const close = screen.getByRole("button", { name: "Tutup" });
    close.focus();
    const forward = new KeyboardEvent("keydown", { key: "Tab", cancelable: true });
    fireEvent(document, forward);
    expect(forward.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(close);
  });

  it("ignores Escape while another modal is on top", async () => {
    const { pushModal } = await import("../lib/modal-stack");
    const onClose = vi.fn();
    render(
      <ScreenshotLightbox src="/api/v1/assets/a-1" alt="SOP" caption="SOP" onClose={onClose} />,
    );
    const outer = pushModal();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    outer.release();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
