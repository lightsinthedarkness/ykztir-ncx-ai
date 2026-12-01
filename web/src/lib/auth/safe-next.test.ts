// @vitest-environment node
import { describe, expect, it } from "vitest";
import { DEFAULT_NEXT, safeNext } from "./safe-next";

describe("safeNext", () => {
  it("keeps same-origin paths", () => {
    expect(safeNext("/triage/abc")).toBe("/triage/abc");
    expect(safeNext("/triage")).toBe("/triage");
    expect(safeNext("/admin/gaps?status=open")).toBe("/admin/gaps?status=open");
  });

  it("strips one or more /app prefixes", () => {
    expect(safeNext("/app/triage/123")).toBe("/triage/123");
    expect(safeNext("/app/admin/gaps?status=open")).toBe("/admin/gaps?status=open");
    expect(safeNext("/app/app/triage")).toBe("/triage");
    expect(safeNext("/app")).toBe("/");
    expect(safeNext("/app/")).toBe("/");
  });

  it("rejects open-redirect and script probes", () => {
    for (const probe of [
      "//evil.com",
      "https://evil.com",
      "http://evil.com/path",
      "javascript:alert(1)",
      "data:text/html,<h1>x</h1>",
      "/\\evil.com",
      "/triage\nfoo",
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

  it("trims surrounding whitespace before validating", () => {
    expect(safeNext("  /triage  ")).toBe("/triage");
  });

  it("falls back when stripping leaves a protocol-relative path", () => {
    expect(safeNext("/app//evil.com")).toBe(DEFAULT_NEXT);
  });
});
