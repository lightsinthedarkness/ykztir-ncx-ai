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
  readonly icon: "automation" | "knowledge" | "audit";
  readonly matchPrefixes: readonly string[];
}> = [
  { to: "/admin/board", label: "Automation", icon: "automation", matchPrefixes: AUTOMATION_PATHS },
  { to: "/admin/documents", label: "Basis SOP", icon: "knowledge", matchPrefixes: KNOWLEDGE_PATHS },
  { to: "/admin/audit", label: "Audit Log", icon: "audit", matchPrefixes: ["/admin/audit"] },
];

function NavIcon({ kind }: { kind: "chat" | "automation" | "knowledge" | "audit" }) {
  if (kind === "chat") {
    return (
      <svg className={styles.navIcon} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
        <path d="M2.5 3.5h11v7.5h-6l-3.2 2.3V11H2.5V3.5Z" strokeLinejoin="round" />
      </svg>
    );
  }
  if (kind === "automation") {
    return (
      <svg className={styles.navIcon} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
        <rect x="2" y="2.5" width="4" height="4" rx="1" />
        <rect x="10" y="2.5" width="4" height="4" rx="1" />
        <rect x="6" y="9.5" width="4" height="4" rx="1" />
        <path d="M4 6.5V8h8V6.5M8 8v1.5" />
      </svg>
    );
  }
  if (kind === "knowledge") {
    return (
      <svg className={styles.navIcon} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
        <path d="M3 2.5h7.5l2.5 2.5v8.5H3v-11Z" strokeLinejoin="round" />
        <path d="M5.5 7h5M5.5 10h3.5" strokeLinecap="round" />
      </svg>
    );
  }
  return (
    <svg className={styles.navIcon} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
      <path d="M8 2 3 4v4.2c0 2.9 2.1 5 5 5.8 2.9-.8 5-2.9 5-5.8V4L8 2Z" strokeLinejoin="round" />
      <path d="m6 8 1.5 1.5L10.5 6.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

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
 * Role-aware persistent Graphite-Pine command rail (desktop) collapsing to a compact header
 * bar on mobile (< 900px). Keeps contextual sub-navigation & live pending counts.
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
  const isTriageRoute = pathname === "/triage" || pathname.startsWith("/triage/");
  const roleLabel =
    session.user?.role === undefined ? "" : (ROLE_LABEL[session.user.role] ?? session.user.role);
  const userInitial = (session.user?.username ?? "U").slice(0, 1);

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
    const meta = document.querySelector('meta[name="theme-color"]');
    if (meta !== null) {
      const computedCanvas = getComputedStyle(document.documentElement)
        .getPropertyValue("--surface-canvas")
        .trim();
      if (computedCanvas.length > 0) {
        meta.setAttribute("content", computedCanvas);
      }
    }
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
      <header className={styles.rail}>
        <div className={styles.brandRow}>
          <span className={styles.brandMark} aria-hidden="true">
            NX
          </span>
          <div className={styles.brandText}>
            <span className={styles.brand} translate="no">MO NCX</span>
            <span className={styles.brandSub}>Portal AI &amp; Otomasi</span>
          </div>
        </div>

        <div className={styles.navGroup}>
          <nav aria-label="Navigasi utama" className={styles.nav}>
            <NavLink to="/triage" className={navClass}>
              <NavIcon kind="chat" />
              <span>Chat</span>
            </NavLink>
            {isAdmin
              ? PRIMARY_ADMIN_LINKS.map((link) => (
                  <NavLink
                    key={link.to}
                    to={link.to}
                    className={() => navClass({ isActive: matchesAny(pathname, link.matchPrefixes) })}
                  >
                    <NavIcon kind={link.icon} />
                    <span>{link.label}</span>
                  </NavLink>
                ))
              : null}
          </nav>
        </div>

        {activeSubLinks === null ? null : (
          <nav aria-label={activeSubLabel} className={styles.subNav}>
            <p className={styles.navGroupLabel}>
              {matchesAny(pathname, AUTOMATION_PATHS) ? "Automation" : "Basis SOP"}
            </p>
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
                        {new Intl.NumberFormat("id-ID").format(count)}
                      </span>
                    ) : null}
                  </NavLink>
                );
              })}
            </div>
          </nav>
        )}

        <div className={styles.railFooter}>
          <div className={styles.userCard}>
            <span className={styles.userAvatar} aria-hidden="true">
              {userInitial}
            </span>
            <div className={styles.userMeta}>
              <span className={styles.username}>{session.user?.username}</span>
              <span className={styles.badge} data-role={session.user?.role}>
                {roleLabel}
              </span>
            </div>
          </div>
          <div className={styles.railActions}>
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
        </div>
      </header>
      <main
        id="main"
        tabIndex={-1}
        className={isTriageRoute ? styles.main + " " + styles.mainTriage : styles.main}
      >
        <Outlet />
      </main>
    </div>
  );
}
