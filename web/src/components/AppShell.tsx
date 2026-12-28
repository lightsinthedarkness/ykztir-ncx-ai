import { useEffect, useState, useSyncExternalStore } from "react";
import { NavLink, Outlet, useLocation, useNavigate } from "react-router-dom";
import { api } from "../lib/api/client";
import type { AdminPendingCountsResponse, Role } from "../lib/api/types";
import {
  getRefreshToken,
  getSession,
  getSessionEpoch,
  revokeSession,
  subscribe,
} from "../lib/auth/store";
import styles from "./AppShell.module.css";

type Theme = "light" | "dark";

interface NavItem {
  readonly to: string;
  readonly label: string;
}

const ROLE_LABEL: Record<Role, string> = {
  admin_sop: "Admin SOP",
  user_kantor: "User Kantor",
};

const AUTOMATION_SUB_LINKS: readonly NavItem[] = [
  { to: "/admin/board", label: "Papan Kanban" },
  { to: "/admin/workflows", label: "Workflow Visual" },
  { to: "/admin/automation", label: "Otomasi & Memori" },
  { to: "/admin/jobs", label: "Antrean Job" },
];

const KNOWLEDGE_SUB_LINKS: readonly NavItem[] = [
  { to: "/admin/documents", label: "Dokumen SOP" },
  { to: "/admin/assets", label: "Review Aset" },
  { to: "/admin/gaps", label: "SOP-Gap" },
  { to: "/admin/feedback", label: "Feedback User" },
];

const AUTOMATION_PATHS = AUTOMATION_SUB_LINKS.map((item) => item.to);
const KNOWLEDGE_PATHS = KNOWLEDGE_SUB_LINKS.map((item) => item.to);

const PRIMARY_ADMIN_LINKS: ReadonlyArray<{
  readonly to: string;
  readonly label: string;
  readonly matchPrefixes: readonly string[];
}> = [
  { to: "/admin/board", label: "Automation", matchPrefixes: AUTOMATION_PATHS },
  { to: "/admin/documents", label: "Basis SOP", matchPrefixes: KNOWLEDGE_PATHS },
  { to: "/admin/audit", label: "Audit Log", matchPrefixes: ["/admin/audit"] },
];

function cssClass(name: string): string {
  return styles[name] ?? "";
}

function navClass({ isActive }: { isActive: boolean }): string {
  return isActive ? cssClass("navLink") + " " + cssClass("active") : cssClass("navLink");
}

function subNavClass({ isActive }: { isActive: boolean }): string {
  return isActive ? cssClass("subNavLink") + " " + cssClass("subNavActive") : cssClass("subNavLink");
}

function matchesAny(pathname: string, prefixes: readonly string[]): boolean {
  return prefixes.some((prefix) => pathname === prefix || pathname.startsWith(prefix + "/"));
}

/**
 * Role-aware shell (spec §3 / F7.4 Item 7): friendly role badges, separate primary `Audit Log`
 * link, contextual sub-tabs with live pending count badges on `Review Aset` & `SOP-Gap`.
 */
export function AppShell() {
  const session = useSyncExternalStore(subscribe, getSession, getSession);
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const [theme, setTheme] = useState<Theme>(() =>
    document.documentElement.dataset.theme === "dark" ? "dark" : "light",
  );
  const [loggingOut, setLoggingOut] = useState(false);
  const [pendingCounts, setPendingCounts] = useState<AdminPendingCountsResponse | null>(null);
  const isAdmin = session.user?.role === "admin_sop";
  const roleLabel =
    session.user?.role === undefined ? "" : (ROLE_LABEL[session.user.role] ?? session.user.role);

  useEffect(() => {
    if (!isAdmin) {
      setPendingCounts(null);
      return;
    }
    let cancelled = false;
    void api
      .getAdminPendingCounts()
      .then((counts) => {
        if (!cancelled) {
          setPendingCounts(counts);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setPendingCounts(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [isAdmin, pathname]);

  const activeSubLinks: readonly NavItem[] | null = !isAdmin
    ? null
    : matchesAny(pathname, AUTOMATION_PATHS)
      ? AUTOMATION_SUB_LINKS
      : matchesAny(pathname, KNOWLEDGE_PATHS)
        ? KNOWLEDGE_SUB_LINKS
        : null;

  const activeSubLabel = matchesAny(pathname, AUTOMATION_PATHS)
    ? "Sub-navigasi Automation"
    : "Sub-navigasi Basis SOP";

  const toggleTheme = () => {
    const next: Theme = theme === "dark" ? "light" : "dark";
    document.documentElement.dataset.theme = next;
    setTheme(next);
  };

  const logout = async () => {
    if (loggingOut) {
      return;
    }
    setLoggingOut(true);
    const refreshToken = getRefreshToken();
    const epoch = getSessionEpoch();
    try {
      await api.logout(refreshToken ?? undefined);
    } catch {
      // Best effort: the local session must end even if the server call fails.
    }
    setLoggingOut(false);
    // A concurrent revoke/re-login already ended this session; do not clobber it.
    if (getSessionEpoch() !== epoch) {
      return;
    }
    revokeSession();
    navigate("/login", { replace: true });
  };

  return (
    <div className={styles.shell}>
      <a className={styles.skip} href="#main">
        Lewati ke konten
      </a>
      <header className={styles.header}>
        <span className={styles.brand}>MO NCX · Portal AI &amp; Automation</span>
        <nav aria-label="Navigasi utama" className={styles.nav}>
          <NavLink to="/triage" className={navClass}>
            Chat
          </NavLink>
          {isAdmin
            ? PRIMARY_ADMIN_LINKS.map((link) => (
                <NavLink
                  key={link.to}
                  to={link.to}
                  className={() => navClass({ isActive: matchesAny(pathname, link.matchPrefixes) })}
                >
                  {link.label}
                </NavLink>
              ))
            : null}
        </nav>
        <div className={styles.user}>
          <span className={styles.username}>{session.user?.username}</span>
          <span className={styles.badge} data-role={session.user?.role}>
            {roleLabel}
          </span>
          <button
            type="button"
            className={styles.action}
            aria-pressed={theme === "dark"}
            onClick={toggleTheme}
          >
            {theme === "dark" ? "Mode Terang" : "Mode Gelap"}
          </button>
          <button
            type="button"
            className={styles.action}
            aria-busy={loggingOut}
            onClick={() => void logout()}
          >
            {loggingOut ? "Keluar..." : "Keluar"}
          </button>
        </div>
      </header>
      {activeSubLinks === null ? null : (
        <nav aria-label={activeSubLabel} className={styles.subNav}>
          <div className={styles.subNavInner}>
            {activeSubLinks.map((item) => {
              const count =
                item.to === "/admin/assets"
                  ? (pendingCounts?.pending_assets_count ?? 0)
                  : item.to === "/admin/gaps"
                    ? (pendingCounts?.open_gaps_count ?? 0)
                    : 0;
              const countLabel =
                item.to === "/admin/assets"
                  ? String(count) + " aset menunggu review"
                  : String(count) + " SOP-Gap terbuka";
              return (
                <NavLink key={item.to} to={item.to} className={subNavClass}>
                  <span>{item.label}</span>
                  {count > 0 ? (
                    <span className={styles.subNavCount} aria-label={countLabel}>
                      {String(count)}
                    </span>
                  ) : null}
                </NavLink>
              );
            })}
          </div>
        </nav>
      )}
      <main id="main" tabIndex={-1} className={styles.main}>
        <Outlet />
      </main>
    </div>
  );
}
