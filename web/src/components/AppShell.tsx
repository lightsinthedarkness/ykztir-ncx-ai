import { useSyncExternalStore, useState } from "react";
import { NavLink, Outlet, useNavigate } from "react-router-dom";
import { api } from "../lib/api/client";
import {
  getRefreshToken,
  getSession,
  getSessionEpoch,
  revokeSession,
  subscribe,
} from "../lib/auth/store";
import styles from "./AppShell.module.css";

type Theme = "light" | "dark";

const ADMIN_LINKS = [
  { to: "/admin/documents", label: "Dokumen SOP" },
  { to: "/admin/assets", label: "Review Aset" },
  { to: "/admin/gaps", label: "SOP-Gap" },
  { to: "/admin/audit", label: "Audit Log" },
  { to: "/admin/automation", label: "Otomasi & Approval" },
  { to: "/admin/feedback", label: "Feedback User" },
  { to: "/admin/jobs", label: "Antrean Job" },
  { to: "/admin/board", label: "Papan Kanban" },
  { to: "/admin/workflows", label: "Workflow Visual" },
] as const;

function cssClass(name: string): string {
  return styles[name] ?? "";
}

function navClass({ isActive }: { isActive: boolean }): string {
  return isActive ? cssClass("navLink") + " " + cssClass("active") : cssClass("navLink");
}

/**
 * Role-aware shell (spec §3): one skip link, one navigation, the signed-in identity, a
 * theme toggle that only touches the document attribute, and a logout that always revokes
 * the in-memory session even when the best-effort API call fails.
 */
export function AppShell() {
  const session = useSyncExternalStore(subscribe, getSession, getSession);
  const navigate = useNavigate();
  const [theme, setTheme] = useState<Theme>(() =>
    document.documentElement.dataset.theme === "dark" ? "dark" : "light",
  );
  const [loggingOut, setLoggingOut] = useState(false);
  const isAdmin = session.user?.role === "admin_sop";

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
        <span className={styles.brand}>MO NCX - Portal Triage SOP</span>
        <nav aria-label="Navigasi utama" className={styles.nav}>
          <NavLink to="/triage" className={navClass}>
            Triage SOP
          </NavLink>
          {isAdmin
            ? ADMIN_LINKS.map((link) => (
                <NavLink key={link.to} to={link.to} className={navClass}>
                  {link.label}
                </NavLink>
              ))
            : null}
        </nav>
        <div className={styles.user}>
          <span className={styles.username}>{session.user?.username}</span>
          <span className={styles.badge}>{session.user?.role}</span>
          <button type="button" className={styles.action} onClick={toggleTheme}>
            {theme === "dark" ? "Mode Terang" : "Mode Gelap"}
          </button>
          <button type="button" className={styles.action} onClick={() => void logout()}>
            {loggingOut ? "Keluar..." : "Keluar"}
          </button>
        </div>
      </header>
      <main id="main" tabIndex={-1} className={styles.main}>
        <Outlet />
      </main>
    </div>
  );
}
