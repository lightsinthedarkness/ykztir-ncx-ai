import { Suspense, lazy } from "react";
import { createBrowserRouter, Link, Navigate } from "react-router-dom";
import type { ComponentType } from "react";
import type { RouteObject } from "react-router-dom";
import { AdminRoute } from "../components/AdminRoute";
import { AppShell } from "../components/AppShell";
import { ProtectedRoute } from "../components/ProtectedRoute";
import { RouteFallback } from "../components/RouteFallback";
import { LoginPage } from "../features/auth/LoginPage";
import { TriageWorkspacePage } from "../features/triage/TriageWorkspacePage";

/**
 * Admin routes are code-split (spec 7.2): all admin page modules leave the landing
 * chunk so every built chunk stays <= 500,000 bytes. Login and Triage stay eager on
 * purpose - both are landing routes, so lazy there would only add a waterfall without
 * cutting a large chunk. The boundary renders RouteFallback (role="status").
 */
function lazyPage(loader: () => Promise<{ default: ComponentType }>) {
  const Lazy = lazy(loader);
  return (
    <Suspense fallback={<RouteFallback />}>
      <Lazy />
    </Suspense>
  );
}

const DocumentsPage = lazyPage(async () => ({
  default: (await import("../features/admin/DocumentsPage")).DocumentsPage,
}));
const AssetsReviewPage = lazyPage(async () => ({
  default: (await import("../features/admin/AssetsReviewPage")).AssetsReviewPage,
}));
const GapsPage = lazyPage(async () => ({
  default: (await import("../features/admin/GapsPage")).GapsPage,
}));
const AuditPage = lazyPage(async () => ({
  default: (await import("../features/admin/AuditPage")).AuditPage,
}));
const AutomationPage = lazyPage(async () => ({
  default: (await import("../features/admin/AutomationPage")).AutomationPage,
}));
const FeedbackPage = lazyPage(async () => ({
  default: (await import("../features/admin/FeedbackPage")).FeedbackPage,
}));
const JobsPage = lazyPage(async () => ({
  default: (await import("../features/admin/JobsPage")).JobsPage,
}));
const KanbanBoardPage = lazyPage(async () => ({
  default: (await import("../features/admin/KanbanBoardPage")).KanbanBoardPage,
}));
const WorkflowsPage = lazyPage(async () => ({
  default: (await import("../features/admin/WorkflowsPage")).WorkflowsPage,
}));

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
              { path: "documents", element: DocumentsPage },
              { path: "assets", element: AssetsReviewPage },
              { path: "gaps", element: GapsPage },
              { path: "audit", element: AuditPage },
              { path: "automation", element: AutomationPage },
              { path: "feedback", element: FeedbackPage },
              { path: "jobs", element: JobsPage },
              { path: "board", element: KanbanBoardPage },
              { path: "workflows", element: WorkflowsPage },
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
