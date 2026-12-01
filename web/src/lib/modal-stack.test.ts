import { afterEach, describe, expect, it, vi } from "vitest";
import { isTopModal, pushModal, trapTab } from "./modal-stack";

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

function twoButtonDialog(): HTMLDivElement {
  const dialog = document.createElement("div");
  const first = document.createElement("button");
  first.textContent = "first";
  const second = document.createElement("button");
  second.textContent = "second";
  dialog.append(first, second);
  document.body.appendChild(dialog);
  return dialog;
}

describe("modal stack", () => {
  it("only reports the most recently pushed modal as top", () => {
    const first = pushModal();
    expect(isTopModal(first.id)).toBe(true);
    const second = pushModal();
    expect(isTopModal(second.id)).toBe(true);
    expect(isTopModal(first.id)).toBe(false);
    second.release();
    expect(isTopModal(first.id)).toBe(true);
    first.release();
    expect(isTopModal(first.id)).toBe(false);
  });

  it("tolerates a double release", () => {
    const handle = pushModal();
    handle.release();
    expect(() => handle.release()).not.toThrow();
    expect(isTopModal(handle.id)).toBe(false);
  });

  it("wraps Shift+Tab from the first to the last focusable element", () => {
    const dialog = twoButtonDialog();
    const buttons = dialog.querySelectorAll("button");
    buttons[0]?.focus();
    const event = new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, cancelable: true });
    trapTab(event, dialog);
    expect(event.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(buttons[1]);
  });

  it("wraps Tab from the last to the first focusable element", () => {
    const dialog = twoButtonDialog();
    const buttons = dialog.querySelectorAll("button");
    buttons[1]?.focus();
    const event = new KeyboardEvent("keydown", { key: "Tab", cancelable: true });
    trapTab(event, dialog);
    expect(event.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(buttons[0]);
  });

  it("leaves Tab in the middle of the dialog alone", () => {
    const dialog = twoButtonDialog();
    const buttons = dialog.querySelectorAll("button");
    buttons[0]?.focus();
    const event = new KeyboardEvent("keydown", { key: "Tab", cancelable: true });
    trapTab(event, dialog);
    expect(event.defaultPrevented).toBe(false);
  });

  it("pulls focus back into the dialog when it escaped", () => {
    const dialog = twoButtonDialog();
    const outside = document.createElement("button");
    document.body.appendChild(outside);
    outside.focus();
    const event = new KeyboardEvent("keydown", { key: "Tab", cancelable: true });
    trapTab(event, dialog);
    expect(event.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(dialog.querySelector("button"));
  });

  it("ignores a null container and a container without focusables", () => {
    const event = new KeyboardEvent("keydown", { key: "Tab", cancelable: true });
    expect(() => trapTab(event, null)).not.toThrow();
    const empty = document.createElement("div");
    document.body.appendChild(empty);
    expect(() => trapTab(event, empty)).not.toThrow();
    expect(event.defaultPrevented).toBe(false);
  });
});
