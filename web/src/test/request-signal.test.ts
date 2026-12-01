import { describe, expect, it } from "vitest";

/**
 * Regression test for the Node 24 + jsdom realm bridge (audit I-0). In the jsdom
 * environment the global AbortController may come from jsdom while Request comes from
 * undici; the setup bridge must keep Request construction working either way.
 */
describe("Request signal realm bridge", () => {
  it("accepts an AbortSignal created in the jsdom realm", () => {
    const controller = new AbortController();
    expect(() => {
      new Request("http://localhost/", { signal: controller.signal });
    }).not.toThrow();
  });

  it("still constructs a request without a signal", () => {
    const request = new Request("http://localhost/path");
    expect(request.url).toBe("http://localhost/path");
    expect(request.signal).toBeDefined();
  });

  it("keeps the native constructor for instanceof checks", () => {
    const request = new Request("http://localhost/");
    expect(request instanceof Request).toBe(true);
  });
});
