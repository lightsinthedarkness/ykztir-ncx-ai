import { useSyncExternalStore } from "react";
import { Navigate, Outlet, useLocation } from "react-router-dom";
import { getAccessToken, subscribe } from "../lib/auth/store";

/**
 * Sends an unauthenticated visitor to /login while preserving the intended path, so the
 * login page can bounce them back with safeNext().
 */
export function ProtectedRoute() {
  const location = useLocation();
  const accessToken = useSyncExternalStore(subscribe, getAccessToken, getAccessToken);

  if (accessToken === null) {
    const next = encodeURIComponent(location.pathname + location.search);
    return <Navigate to={"/login?next=" + next} replace />;
  }
  return <Outlet />;
}
