/**
 * One place that owns everything which must be cancelled or released when a session ends:
 * in-flight streams, image fetches and blob: object URLs. Logout and
 * REFRESH_REUSE_DETECTED both call cleanupAll().
 */

const controllers = new Set<AbortController>();
const blobUrls = new Set<string>();

/** Registers a controller; the returned disposer removes it once the work settles. */
export function registerAbort(controller: AbortController): () => void {
  controllers.add(controller);
  return () => {
    controllers.delete(controller);
  };
}

export function registerBlobUrl(url: string): void {
  blobUrls.add(url);
}

/** Revokes immediately when the URL is still registered. */
export function releaseBlobUrl(url: string): void {
  if (blobUrls.delete(url)) {
    URL.revokeObjectURL(url);
  }
}

/** Aborts every controller and revokes every object URL. Safe to call repeatedly. */
export function cleanupAll(): void {
  for (const controller of controllers) {
    controller.abort();
  }
  controllers.clear();
  for (const url of blobUrls) {
    URL.revokeObjectURL(url);
  }
  blobUrls.clear();
}

export function activeCounts(): { controllers: number; blobUrls: number } {
  return { controllers: controllers.size, blobUrls: blobUrls.size };
}
