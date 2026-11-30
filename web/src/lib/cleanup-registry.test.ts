// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  activeCounts,
  cleanupAll,
  registerAbort,
  registerBlobUrl,
  releaseBlobUrl,
} from "./cleanup-registry";

describe("cleanup registry", () => {
  beforeEach(() => {
    cleanupAll();
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => undefined);
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("aborts every registered controller on cleanup", () => {
    const first = new AbortController();
    const second = new AbortController();
    registerAbort(first);
    registerAbort(second);

    expect(activeCounts().controllers).toBe(2);
    cleanupAll();

    expect(first.signal.aborted).toBe(true);
    expect(second.signal.aborted).toBe(true);
    expect(activeCounts().controllers).toBe(0);
  });

  it("drops a controller when its disposer runs", () => {
    const controller = new AbortController();
    const dispose = registerAbort(controller);
    expect(activeCounts().controllers).toBe(1);

    dispose();
    expect(activeCounts().controllers).toBe(0);
    cleanupAll();
    expect(controller.signal.aborted).toBe(false);
  });

  it("revokes registered blob URLs exactly once", () => {
    registerBlobUrl("blob:one");
    registerBlobUrl("blob:two");
    expect(activeCounts().blobUrls).toBe(2);

    releaseBlobUrl("blob:one");
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:one");
    expect(activeCounts().blobUrls).toBe(1);

    cleanupAll();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:two");
    expect(activeCounts().blobUrls).toBe(0);
  });

  it("ignores a release for an unknown URL", () => {
    releaseBlobUrl("blob:unknown");
    expect(URL.revokeObjectURL).not.toHaveBeenCalled();
  });

  it("is idempotent", () => {
    const controller = new AbortController();
    registerAbort(controller);
    registerBlobUrl("blob:x");

    cleanupAll();
    cleanupAll();

    expect(URL.revokeObjectURL).toHaveBeenCalledTimes(1);
    expect(activeCounts()).toEqual({ controllers: 0, blobUrls: 0 });
  });
});
