import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
// Local, bundled fonts: no Google Fonts, no CDN (spec §4.2).
import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "./styles/tokens.css";
import "./styles/global.css";
import App from "./App";

const container = document.getElementById("root");
if (!container) {
  throw new Error("root element is missing from index.html");
}

createRoot(container).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
