/**
 * Minimal modal stack: only the top-most dialog reacts to Escape/Tab, so a screenshot
 * lightbox opened from the handover modal closes first and leaves the modal open.
 */
export interface ModalHandle {
  id: symbol;
  release: () => void;
}

const stack: symbol[] = [];

export function pushModal(): ModalHandle {
  const id = Symbol("modal");
  stack.push(id);
  return {
    id,
    release: () => {
      const index = stack.indexOf(id);
      if (index >= 0) {
        stack.splice(index, 1);
      }
    },
  };
}

export function isTopModal(id: symbol): boolean {
  return stack.length > 0 && stack[stack.length - 1] === id;
}

const FOCUSABLE =
  'a[href], button:not([disabled]), textarea:not([disabled]), input:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** Wraps Tab / Shift+Tab inside the dialog so focus cannot leave it. */
export function trapTab(event: KeyboardEvent, container: HTMLElement | null): void {
  if (container === null) {
    return;
  }
  const nodes = Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE));
  const first = nodes[0];
  const last = nodes[nodes.length - 1];
  if (first === undefined || last === undefined) {
    return;
  }
  if (!container.contains(document.activeElement)) {
    event.preventDefault();
    (event.shiftKey ? last : first).focus();
    return;
  }
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first.focus();
  }
}
