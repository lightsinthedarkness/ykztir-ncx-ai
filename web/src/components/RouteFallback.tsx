import styles from "./RouteFallback.module.css";

/**
 * Suspense fallback for the lazy admin routes (spec 7.2). Announced through
 * role="status" + aria-live="polite", styled with token classes and never with an inline
 * style (the portal CSP is style-src 'self'), and given a min-height so swapping in the
 * real page does not shift the layout (CLS).
 */
export function RouteFallback() {
  return (
    <p className={styles.fallback} role="status" aria-live="polite">
      Memuat halaman…
    </p>
  );
}
