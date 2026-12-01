// @vitest-environment node
import { describe, expect, it } from "vitest";
import { DEFAULT_NEXT, safeNext } from "./safe-next";

describe("safeNext", () => {
  it("keeps same-origin paths", () => {
    expect(safeNext("/triage/abc")).toBe("/triage/abc");
    expect(safeNext("/triage")).toBe("/triage");
    expect(safeNext("/admin/gaps?status=open")).toBe("/admin/gaps?status=open");
  });

  it("strips one or more /app prefixes, including query-only and hash-only forms", () => {
    expect(safeNext("/app/triage/123")).toBe("/triage/123");
    expect(safeNext("/app/admin/gaps?status=open")).toBe("/admin/gaps?status=open");
    expect(safeNext("/app/app/triage")).toBe("/triage");
    expect(safeNext("/app")).toBe("/");
    expect(safeNext("/app/")).toBe("/");
    expect(safeNext("/app?tab=1")).toBe("/?tab=1");
    expect(safeNext("/app#x")).toBe("/#x");
  });

  it("refuses /login as a destination to avoid a bounce loop", () => {
    expect(safeNext("/login")).toBe(DEFAULT_NEXT);
    expect(safeNext("/login?next=/triage")).toBe(DEFAULT_NEXT);
    expect(safeNext("/app/login")).toBe(DEFAULT_NEXT);
  });

  it("rejects open-redirect and script probes", () => {
    for (const probe of [
      "//evil.com",
      "https://evil.com",
      "http://evil.com/path",
      "javascript:alert(1)",
      "data:text/html,<h1>x</h1>",
      "/\\evil.com",
      "/triage\r\nInjected: 1",
      "/tri age",
      "triage",
      "",
      "   ",
    ]) {
      expect(safeNext(probe)).toBe(DEFAULT_NEXT);
    }
    expect(safeNext(null)).toBe(DEFAULT_NEXT);
    expect(safeNext(undefined)).toBe(DEFAULT_NEXT);
  });

  it("rejects percent-encoded protocol-relative paths", () => {
    expect(safeNext("/%2f/evil.com")).toBe(DEFAULT_NEXT);
    expect(safeNext("/%5cevil.com")).toBe(DEFAULT_NEXT);
    expect(safeNext("/%zz")).toBe(DEFAULT_NEXT);
  });

  it("trims surrounding whitespace before validating", () => {
    expect(safeNext("  /triage  ")).toBe("/triage");
  });

  it("falls back when stripping leaves a protocol-relative path", () => {
    expect(safeNext("/app//evil.com")).toBe(DEFAULT_NEXT);
  });
});
