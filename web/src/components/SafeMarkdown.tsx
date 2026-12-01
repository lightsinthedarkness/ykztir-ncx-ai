import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import type { Components } from "react-markdown";
import { CodeBlock } from "./CodeBlock";
import { safeUrlTransform } from "../lib/url/safe-url";
import styles from "./markdown.module.css";

const components: Components = {
  pre: ({ children }) => <>{children}</>,
  code: ({ className, children }) => {
    const text = String(children ?? "");
    const match = /language-([\w-]+)/.exec(className ?? "");
    const fenced = match !== null || text.includes("\n");
    if (fenced) {
      return <CodeBlock code={text.replace(/\n$/, "")} language={match?.[1] ?? null} />;
    }
    return <code className={styles.inlineCode}>{children}</code>;
  },
  a: ({ href, children }) => {
    const safe = safeUrlTransform(href ?? "");
    if (safe.length === 0 || safe.startsWith("#")) {
      return <span>{children}</span>;
    }
    if (safe.startsWith("http")) {
      return (
        <a href={safe} target="_blank" rel="noopener noreferrer">
          {children}
        </a>
      );
    }
    return <a href={safe}>{children}</a>;
  },
};

interface SafeMarkdownProps {
  markdown: string;
  className?: string;
}

/** Markdown without rehype-raw: raw HTML never becomes DOM, so no script/iframe/onerror. */
export function SafeMarkdown({ markdown, className }: SafeMarkdownProps) {
  return (
    <div className={className === undefined ? styles.markdown : styles.markdown + " " + className}>
      <ReactMarkdown remarkPlugins={[remarkGfm]} urlTransform={safeUrlTransform} components={components}>
        {markdown}
      </ReactMarkdown>
    </div>
  );
}
