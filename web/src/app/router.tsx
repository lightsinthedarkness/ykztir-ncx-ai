import { createBrowserRouter, Link, Navigate } from "react-router-dom";
import type { RouteObject } from "react-router-dom";
import { AdminRoute } from "../components/AdminRoute";
import { AppShell } from "../components/AppShell";
import { ProtectedRoute } from "../components/ProtectedRoute";
import { LoginPage } from "../features/auth/LoginPage";
import { AssetsReviewPage } from "../features/admin/AssetsReviewPage";
import { DocumentsPage } from "../features/admin/DocumentsPage";
import { GapsPage } from "../features/admin/GapsPage";
import { AuditPage } from "../features/admin/AuditPage";
import { TriageWorkspacePage } from "../features/triage/TriageWorkspacePage";

/** The single route table; tests build a memory router from it. */
export const routes: RouteObject[] = [
  { path: "/login", element: <LoginPage /> },
  {
    path: "/",
    element: <ProtectedRoute />,
    children: [
      {
        element: <AppShell />,
        children: [
          { index: true, element: <Navigate to="/triage" replace /> },
          { path: "triage", element: <TriageWorkspacePage /> },
          { path: "triage/:sessionId", element: <TriageWorkspacePage /> },
          {
            path: "admin",
            element: <AdminRoute />,
            children: [
              { index: true, element: <Navigate to="/admin/documents" replace /> },
              { path: "documents", element: <DocumentsPage /> },
              { path: "assets", element: <AssetsReviewPage /> },
              { path: "gaps", element: <GapsPage /> },
              { path: "audit", element: <AuditPage /> },
            ],
          },
        ],
      },
    ],
  },
  {
    path: "*",
    element: (
      <main>
        <h1>Halaman tidak ditemukan</h1>
        <p>Periksa kembali alamat halaman.</p>
        <Link to="/triage">Kembali ke Triage</Link>
      </main>
    ),
  },
];

export function createAppRouter() {
  return createBrowserRouter(routes, { basename: "/app" });
}
