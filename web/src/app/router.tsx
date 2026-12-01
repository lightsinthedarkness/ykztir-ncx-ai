import { createBrowserRouter, Link, Navigate } from "react-router-dom";
import type { RouteObject } from "react-router-dom";
import { AdminRoute } from "../components/AdminRoute";
import { AppShell } from "../components/AppShell";
import { PlaceholderPage } from "../components/PlaceholderPage";
import { ProtectedRoute } from "../components/ProtectedRoute";
import { LoginPage } from "../features/auth/LoginPage";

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
          {
            path: "triage",
            element: (
              <PlaceholderPage
                title="Workspace Triage"
                description="Percakapan triage empat tahap akan tampil di sini."
              />
            ),
          },
          {
            path: "triage/:sessionId",
            element: (
              <PlaceholderPage
                title="Workspace Triage"
                description="Sesi triage terpilih akan tampil di sini."
              />
            ),
          },
          {
            path: "admin",
            element: <AdminRoute />,
            children: [
              { index: true, element: <Navigate to="/admin/documents" replace /> },
              {
                path: "documents",
                element: (
                  <PlaceholderPage
                    title="Dokumen SOP"
                    description="Registry dokumen SOP akan tampil di sini."
                  />
                ),
              },
              {
                path: "assets",
                element: (
                  <PlaceholderPage
                    title="Review Aset"
                    description="Antrean review aset SOP akan tampil di sini."
                  />
                ),
              },
              {
                path: "gaps",
                element: (
                  <PlaceholderPage
                    title="SOP-Gap"
                    description="Backlog SOP-Gap akan tampil di sini."
                  />
                ),
              },
              {
                path: "audit",
                element: (
                  <PlaceholderPage
                    title="Audit Log"
                    description="Audit log dan verifikasi rantai hash akan tampil di sini."
                  />
                ),
              },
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
