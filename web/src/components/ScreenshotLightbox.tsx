import { useEffect, useRef } from "react";
import { AuthenticatedImage } from "./AuthenticatedImage";
import styles from "./markdown.module.css";

interface ScreenshotLightboxProps {
  src: string;
  alt: string;
  caption: string;
  onClose: () => void;
}

/** Accessible modal viewer for one approved SOP screenshot. */
export function ScreenshotLightbox({ src, alt, caption, onClose }: ScreenshotLightboxProps) {
  const closeRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    closeRef.current?.focus();
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        onClose();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [onClose]);


  return (
    <div
      className={styles.backdrop}
      role="presentation"
      onClick={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={caption}
        className={styles.dialog}
      >
        <AuthenticatedImage src={src} alt={alt} className={styles.lightboxImage} />
        <p>{caption}</p>
        <div className={styles.dialogActions}>
          <button ref={closeRef} type="button" className={styles.copyButton} onClick={onClose}>
            Tutup
          </button>
        </div>
      </div>
    </div>
  );
}
