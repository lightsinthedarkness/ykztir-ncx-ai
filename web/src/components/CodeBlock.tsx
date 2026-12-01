import { useState } from "react";
import { ADVISORY_TEXT, copyText } from "../lib/clipboard";
import styles from "./markdown.module.css";

interface CodeBlockProps {
  code: string;
  language: string | null;
}

/** Fenced block: language label, Copy, and the mandatory advisory banner. Advisory-only. */
export function CodeBlock({ code, language }: CodeBlockProps) {
  const [copied, setCopied] = useState(false);
  return (
    <figure className={styles.codeBlock}>
      <figcaption className={styles.codeHeader}>
        <span className={styles.codeLanguage}>{language ?? "text"}</span>
        <button
          type="button"
          className={styles.copyButton}
          onClick={() => {
            void copyText(code).then((ok) => {
              setCopied(ok);
            });
          }}
        >
          Salin
        </button>
        <span role="status" aria-live="polite" className={styles.copyStatus}>
          {copied ? "Tersalin" : ""}
        </span>
      </figcaption>
      <pre className={styles.codePre}>
        <code>{code}</code>
      </pre>
      <p className={styles.advisory}>{ADVISORY_TEXT}</p>
    </figure>
  );
}
