import type { ReactNode } from "react";
import { Link, useInRouterContext } from "react-router-dom";
import styles from "./admin.module.css";

interface AdminPageHeaderProps {
  /** Group breadcrumb label (e.g. "Automation" or "Basis SOP"). Omit for direct primary links like Audit Log. */
  group?: string;
  /** Group link destination when `group` is provided. */
  groupTo?: string;
  /** Active page title rendered as the single <h1>. */
  title: string;
  /** One-sentence orientation description of the page's purpose. */
  description: string;
  /** Optional inline badge next to the title (e.g. Kanban live status pill). */
  titleBadge?: ReactNode;
}

/** Shared orientation header (breadcrumb + 1-sentence purpose) across all 9 Admin routes (F7.4 Item 7). */
export function AdminPageHeader({
  group,
  groupTo,
  title,
  description,
  titleBadge,
}: AdminPageHeaderProps) {
  const inRouter = useInRouterContext();
  return (
    <div className={styles.pageHeader}>
      <nav aria-label="Breadcrumb" className={styles.breadcrumb}>
        <span>Admin</span>
        {group !== undefined ? (
          <>
            <span aria-hidden="true">/</span>
            {inRouter && groupTo !== undefined ? (
              <Link to={groupTo} className={styles.breadcrumbLink}>
                {group}
              </Link>
            ) : (
              <span>{group}</span>
            )}
          </>
        ) : null}
        <span aria-hidden="true">/</span>
        <span aria-current="page" className={styles.breadcrumbCurrent}>
          {title}
        </span>
      </nav>
      <h1>{title}</h1>
      <div className={styles.pageHeaderMeta}>
        <p className={styles.pageDescription}>{description}</p>
        {titleBadge}
      </div>
    </div>
  );
}
