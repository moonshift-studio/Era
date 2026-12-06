import React from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App";

import "glass-ui/styles.css";
import "./styles.css";

// Every window is a separate webview with its own JS realm, so React's
// client `useId` counter restarts at 0 in each one — the Nth `useId()` call
// in two windows yields the same string. Those ids key the single global
// native MenuGlassManager, so identical keys let one window re-anchor (and
// hide) another window's glass. Namespacing per window keeps every id unique.
const identifierPrefix = getCurrentWindow().label;

ReactDOM.createRoot(document.getElementById("root") as HTMLElement, {
  identifierPrefix,
}).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
