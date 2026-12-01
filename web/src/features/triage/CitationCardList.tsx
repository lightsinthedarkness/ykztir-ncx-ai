import { useRef, useState } from "react";
import { AuthenticatedImage } from "../../components/AuthenticatedImage";
import { ScreenshotLightbox } from "../../components/ScreenshotLightbox";
import type { CitationGap, CitationHit, CitationStatus } from "../../lib/api/types";
import { GapBanner } from "./GapBanner";
import styles from "./citation.module.css";

export interface CitationPayload {
  status: CitationStatus;
  hits: CitationHit[];
  gap?: CitationGap | null;
}

function shortHash(value: string): string {
  return value.length <= 12 ? value : value.slice(0, 12) + "…";
}

interface CitationCardListProps {
  citations: CitationPayload;
}

/**
 * Approved SOP citations. Only asset_ids carried by a hit are requested, and each image
 * goes through AuthenticatedImage (bearer header, blob URL), never a token in the URL.
 */
export function CitationCardList({ citations }: CitationCardListProps) {
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const [active, setActive] = useState<{ src: string; caption: string } | null>(null);

  if (citations.status === "no_sop_match") {
    return <GapBanner gap={citations.gap ?? null} />;
  }
  if (citations.status === "none") {
    return null;
  }

  const close = () => {
    setActive(null);
    triggerRef.current?.focus();
  };

  return (
    <>
      <ul className={styles.list} aria-label="Sitasi SOP">
        {citations.hits.map((hit, index) => (
          <li
            key={
              hit.doc_id +
              ":" +
              String(hit.doc_version) +
              ":" +
              hit.content_sha256 +
              ":" +
              String(index)
            }
            className={styles.card}
          >
            <div className={styles.header}>
              <h4 className={styles.title} title={hit.doc_id}>
                {hit.source_filename}
              </h4>
              <span className={styles.badge}>{hit.segment}</span>
              <span className={styles.badge}>{"v" + String(hit.doc_version)}</span>
            </div>
            <p className={styles.meta}>
              <span>{hit.section_heading}</span>
              <span>
                {"doc: "}
                <span className={styles.hash}>{shortHash(hit.doc_id)}</span>
              </span>
              <span title={hit.content_sha256}>
                {"sha: "}
                <span className={styles.hash}>{shortHash(hit.content_sha256)}</span>
              </span>
            </p>
            {hit.asset_ids.length === 0 ? null : (
              <ul className={styles.thumbs}>
                {hit.asset_ids.map((assetId, assetIndex) => {
                  const src = "/api/v1/assets/" + encodeURIComponent(assetId);
                  const caption = hit.source_filename + " — " + hit.section_heading;
                  return (
                    <li key={assetId}>
                      <button
                        type="button"
                        className={styles.thumbButton}
                        aria-label={
                          "Buka screenshot " +
                          hit.section_heading +
                          " (" +
                          String(assetIndex + 1) +
                          "/" +
                          String(hit.asset_ids.length) +
                          ")"
                        }
                        onClick={(event) => {
                          triggerRef.current = event.currentTarget;
                          setActive({ src, caption });
                        }}
                      >
                        <AuthenticatedImage
                          src={src}
                          alt={hit.section_heading}
                          className={styles.thumbImage}
                        />
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </li>
        ))}
      </ul>
      {active === null ? null : (
        <ScreenshotLightbox
          src={active.src}
          alt={active.caption}
          caption={active.caption}
          onClose={close}
        />
      )}
    </>
  );
}
