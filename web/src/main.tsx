import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { RouterProvider } from "react-router-dom";
// Local, bundled fonts: no Google Fonts, no CDN (spec §4.2).
import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "./styles/tokens.css";
import "./styles/global.css";
import { createAppRouter } from "./app/router";

const container = document.getElementById("root");
if (!container) {
  throw new Error("root element is missing from index.html");
}

const router = createAppRouter();

createRoot(container).render(
  <StrictMode>
    <RouterProvider router={router} />
  </StrictMode>,
);
