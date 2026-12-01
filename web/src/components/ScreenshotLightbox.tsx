import { useEffect, useRef } from "react";
import { isTopModal, pushModal, trapTab } from "../lib/modal-stack";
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
  const dialogRef = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    const previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    closeRef.current?.focus();
    const modal = pushModal();
    const onKey = (event: KeyboardEvent) => {
      if (!isTopModal(modal.id)) {
        return;
      }
      if (event.key === "Escape") {
        event.stopPropagation();
        onCloseRef.current();
        return;
      }
      if (event.key === "Tab") {
        trapTab(event, dialogRef.current);
      }
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
      modal.release();
      previouslyFocused?.focus();
    };
  }, []);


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
        ref={dialogRef}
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
