import { useSyncExternalStore } from "react";
import { Link, Outlet } from "react-router-dom";
import { getSession, subscribe } from "../lib/auth/store";
import type { Role } from "../lib/api/wire";

function currentRole(): Role | null {
  return getSession().user?.role ?? null;
}

function AccessDenied() {
  return (
    <section role="alert" aria-labelledby="access-denied-title">
      <h1 id="access-denied-title">403 Akses Ditolak</h1>
      <p>Halaman ini hanya tersedia untuk peran Admin SOP.</p>
      <Link to="/triage">Kembali ke Triage SOP</Link>
    </section>
  );
}

/** Admin-only branch of the router: user_kantor never renders the admin pages. */
export function AdminRoute() {
  const role = useSyncExternalStore(subscribe, currentRole, currentRole);

  if (role !== "admin_sop") {
    return <AccessDenied />;
  }
  return <Outlet />;
}
