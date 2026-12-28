import { useMemo, useRef, useState } from "react";
import { AuthenticatedImage } from "../../components/AuthenticatedImage";
import { ScreenshotLightbox } from "../../components/ScreenshotLightbox";
import type {
  CitationGap,
  CitationHit,
  CitationStatus,
  GroundingStatus,
  SopSegment,
} from "../../lib/api/types";
import { GapBanner } from "./GapBanner";
import styles from "./citation.module.css";

export interface CitationPayload {
  status: CitationStatus;
  hits: CitationHit[];
  gap?: CitationGap | null;
  grounding_status?: GroundingStatus;
}

type VerificationState = "pending_preview" | "verified" | "neutral" | "unverified";

interface GroupedAsset {
  assetId: string;
  sectionHeading: string;
}

interface GroupedCitation {
  key: string;
  doc_id: string;
  source_filename: string;
  segment: SopSegment;
  doc_version: number;
  content_sha256: string;
  sectionHeadings: string[];
  assets: GroupedAsset[];
}

const SLIDE_HEADING_RE = /^slide\s+(\d+)$/i;

function shortHash(value: string): string {
  return value.length <= 12 ? value : value.slice(0, 12) + "…";
}

function formatSectionHeadings(headings: string[]): string {
  if (headings.length === 0) {
    return "";
  }
  const slideNumbers: string[] = [];
  const otherHeadings: string[] = [];
  for (const heading of headings) {
    const match = SLIDE_HEADING_RE.exec(heading);
    if (match !== null && match[1] !== undefined) {
      slideNumbers.push(match[1]);
    } else {
      otherHeadings.push(heading);
    }
  }
  const parts: string[] = [];
  if (slideNumbers.length > 0) {
    parts.push("Slide " + slideNumbers.join(", "));
  }
  if (otherHeadings.length > 0) {
    parts.push(otherHeadings.join(", "));
  }
  return parts.join(" · ");
}

function groupCitations(hits: CitationHit[]): GroupedCitation[] {
  const byDocVersion = new Map<
    string,
    {
      group: GroupedCitation;
      seenHeadings: Set<string>;
      seenAssets: Set<string>;
    }
  >();

  for (const hit of hits) {
    const key = hit.doc_id + ":" + String(hit.doc_version);
    let entry = byDocVersion.get(key);
    if (entry === undefined) {
      entry = {
        group: {
          key,
          doc_id: hit.doc_id,
          source_filename: hit.source_filename,
          segment: hit.segment,
          doc_version: hit.doc_version,
          content_sha256: hit.content_sha256,
          sectionHeadings: [],
          assets: [],
        },
        seenHeadings: new Set<string>(),
        seenAssets: new Set<string>(),
      };
      byDocVersion.set(key, entry);
    }

    const heading = hit.section_heading.trim();
    if (heading.length > 0 && !entry.seenHeadings.has(heading)) {
      entry.seenHeadings.add(heading);
      entry.group.sectionHeadings.push(heading);
    }

    for (const assetId of hit.asset_ids) {
      if (!entry.seenAssets.has(assetId)) {
        entry.seenAssets.add(assetId);
        entry.group.assets.push({
          assetId,
          sectionHeading: heading.length > 0 ? heading : hit.source_filename,
        });
      }
    }
  }

  return Array.from(byDocVersion.values(), (entry) => entry.group);
}

function resolveVerificationState(
  citations: CitationPayload,
  streamingPreview: boolean,
  partial: boolean,
  unverifiedNotice: boolean,
): VerificationState {
  if (streamingPreview) {
    return "pending_preview";
  }
  if (unverifiedNotice || citations.grounding_status === "unverified") {
    return "unverified";
  }
  if (partial) {
    return "neutral";
  }
  if (citations.grounding_status === "verified") {
    return "verified";
  }
  return "neutral";
}

const VERIFICATION_LABEL: Record<VerificationState, string> = {
  pending_preview: "Referensi SOP · Memverifikasi...",
  verified: "Terverifikasi",
  neutral: "Referensi SOP",
  unverified: "Perlu tinjauan manual",
};

interface CitationCardListProps {
  citations: CitationPayload;
  streamingPreview?: boolean;
  partial?: boolean;
  unverifiedNotice?: boolean;
}

/**
 * Approved SOP citations with compact always-visible status pills driven exclusively by the
 * single server-owned `grounding_status` rule (SPEC-F7 D8 #5 / B05 / C04). Technical hashes
 * (`doc_id`, `content_sha256`) live inside a nested collapsible `Detail Teknis / Audit` section.
 */
export function CitationCardList({
  citations,
  streamingPreview = false,
  partial = false,
  unverifiedNotice = false,
}: CitationCardListProps) {
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const [active, setActive] = useState<{ src: string; caption: string } | null>(null);
  const groups = useMemo(() => groupCitations(citations.hits), [citations.hits]);

  if (citations.status === "no_sop_match") {
    return <GapBanner gap={citations.gap ?? null} />;
  }
  if (citations.status === "none") {
    return null;
  }

  const verificationState = resolveVerificationState(
    citations,
    streamingPreview,
    partial,
    unverifiedNotice,
  );
  const pillClass =
    verificationState === "verified"
      ? styles.statusPill + " " + styles.statusVerified
      : verificationState === "unverified"
        ? styles.statusPill + " " + styles.statusUnverified
        : styles.statusPill + " " + styles.statusNeutral;

  const close = () => {
    setActive(null);
    triggerRef.current?.focus();
  };

  const docCount = groups.length;
  const hitCount = citations.hits.length;

  return (
    <>
      <div className={styles.pillRow} aria-label="Ringkasan verifikasi SOP">
        <span className={pillClass}>{VERIFICATION_LABEL[verificationState]}</span>
        {groups.map((group) => (
          <span key={group.key} className={styles.docPill}>
            <span className={styles.docPillName}>{group.source_filename}</span>
            <span className={styles.badge}>{group.segment}</span>
            <span className={styles.badge}>{"v" + String(group.doc_version)}</span>
          </span>
        ))}
      </div>
      <details className={styles.panel}>
        <summary className={styles.summary}>
          {"Sumber SOP (" +
            String(docCount) +
            " dokumen · " +
            String(hitCount) +
            " referensi)"}
        </summary>
        <ul className={styles.list} aria-label="Sitasi SOP">
          {groups.map((group) => {
            const combinedHeadings = formatSectionHeadings(group.sectionHeadings);
            return (
              <li key={group.key} className={styles.card}>
                <div className={styles.header}>
                  <h4 className={styles.title} title={group.doc_id}>
                    {group.source_filename}
                  </h4>
                  <span className={styles.badge}>{group.segment}</span>
                  <span className={styles.badge}>{"v" + String(group.doc_version)}</span>
                </div>
                {combinedHeadings.length === 0 ? null : (
                  <p className={styles.meta}>
                    <span>{combinedHeadings}</span>
                  </p>
                )}
                <details className={styles.techDetails}>
                  <summary className={styles.techSummary}>Detail Teknis / Audit</summary>
                  <p className={styles.meta}>
                    <span>
                      {"doc: "}
                      <span className={styles.hash}>{shortHash(group.doc_id)}</span>
                    </span>
                    <span title={group.content_sha256}>
                      {"sha: "}
                      <span className={styles.hash}>{shortHash(group.content_sha256)}</span>
                    </span>
                  </p>
                </details>
                {group.assets.length === 0 ? null : (
                  <ul className={styles.thumbs}>
                    {group.assets.map((asset, assetIndex) => {
                      const src = "/api/v1/assets/" + encodeURIComponent(asset.assetId);
                      const caption = group.source_filename + " — " + asset.sectionHeading;
                      return (
                        <li key={asset.assetId}>
                          <button
                            type="button"
                            className={styles.thumbButton}
                            aria-label={
                              "Buka screenshot " +
                              asset.sectionHeading +
                              " (" +
                              String(assetIndex + 1) +
                              "/" +
                              String(group.assets.length) +
                              ")"
                            }
                            onClick={(event) => {
                              triggerRef.current = event.currentTarget;
                              setActive({ src, caption });
                            }}
                          >
                            <AuthenticatedImage
                              src={src}
                              alt={asset.sectionHeading}
                              className={styles.thumbImage}
                            />
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </li>
            );
          })}
        </ul>
      </details>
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
