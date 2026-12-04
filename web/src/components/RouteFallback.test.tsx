import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { RouteFallback } from "./RouteFallback";

describe("RouteFallback", () => {
  it("announces the pending page without an inline style", () => {
    render(<RouteFallback />);

    const status = screen.getByRole("status");
    expect(status.textContent).toMatch(/Memuat halaman/);
    expect(status.getAttribute("aria-live")).toBe("polite");
    expect(status.getAttribute("style")).toBeNull();
    expect(status.className).not.toBe("");
  });
});
