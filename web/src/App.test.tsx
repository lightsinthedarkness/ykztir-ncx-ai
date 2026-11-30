import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import App from "./App";

// Vitest globals are off on purpose (explicit imports); Testing Library's auto-cleanup
// only registers itself when afterEach is global, so register it here.
afterEach(cleanup);

describe("App shell", () => {
  it("renders the portal heading", () => {
    render(<App />);
    const heading = screen.getByRole("heading", { level: 1 });
    expect(heading.textContent).toContain("Portal Triage");
  });

  it("renders exactly one advisory footer", () => {
    render(<App />);
    const footer = screen.getByRole("contentinfo");
    expect(footer.textContent).toContain("Advisory only");
  });
});
