import { useEffect, useRef, useState } from "react";
import { authFetch, parseErrorEnvelope } from "../lib/api/auth-fetch";
import { getAccessToken, subscribe } from "../lib/auth/store";
import { registerAbort, registerBlobUrl, releaseBlobUrl } from "../lib/cleanup-registry";

export type ImageState = "loading" | "ready" | "error";

interface AuthenticatedImageProps {
  src: string;
  alt: string;
  className?: string | undefined;
  onReviewStatus?: (status: string) => void;
  onStateChange?: (state: ImageState) => void;
}

/**
 * Fetches a gated asset with a bearer header and renders it from a blob URL. The portal
 * never puts a token in a query string, so an <img src> pointing at the API cannot work.
 *
 * Callbacks live in refs so the fetch effect depends on src alone: an inline parent
 * callback must not re-fetch the image. A cancelled load never calls a stale callback and
 * never creates an object URL, so revoke count always matches create count.
 */
export function AuthenticatedImage({
  src,
  alt,
  className,
  onReviewStatus,
  onStateChange,
}: AuthenticatedImageProps) {
  const [state, setState] = useState<ImageState>("loading");
  const [objectUrl, setObjectUrl] = useState<string | null>(null);
  const onReviewStatusRef = useRef(onReviewStatus);
  const onStateChangeRef = useRef(onStateChange);

  useEffect(() => {
    onReviewStatusRef.current = onReviewStatus;
  }, [onReviewStatus]);

  useEffect(() => {
    onStateChangeRef.current = onStateChange;
  }, [onStateChange]);

  useEffect(() => {
    const controller = new AbortController();
    const unregister = registerAbort(controller);
    let created: string | null = null;
    let cancelled = false;

    setState("loading");
    setObjectUrl(null);
    onStateChangeRef.current?.("loading");

    const load = async () => {
      try {
        const response = await authFetch(src, {
          signal: controller.signal,
          headers: { Accept: "image/*" },
        });
        if (!response.ok) {
          throw await parseErrorEnvelope(response);
        }
        const reviewStatus = response.headers.get("x-review-status");
        const blob = await response.blob();
        if (cancelled || controller.signal.aborted) {
          return;
        }
        if (reviewStatus !== null) {
          onReviewStatusRef.current?.(reviewStatus);
        }
        created = URL.createObjectURL(blob);
        registerBlobUrl(created);
        setObjectUrl(created);
        setState("ready");
        onStateChangeRef.current?.("ready");
      } catch {
        if (!cancelled) {
          setState("error");
          onStateChangeRef.current?.("error");
        }
      } finally {
        unregister();
      }
    };
    void load();

    return () => {
      cancelled = true;
      controller.abort();
      unregister();
      if (created !== null) {
        releaseBlobUrl(created);
      }
    };
  }, [src]);

  useEffect(
    () =>
      subscribe(() => {
        if (getAccessToken() === null) {
          setState("error");
          setObjectUrl(null);
        }
      }),
    [],
  );

  if (state === "ready" && objectUrl !== null) {
    return <img src={objectUrl} alt={alt} className={className} />;
  }
  if (state === "error") {
    return (
      <p role="img" aria-label={alt} className="image-error">
        Gambar tidak tersedia.
      </p>
    );
  }
  return (
    <p role="status" className="image-loading">
      Memuat gambar...
    </p>
  );
}
