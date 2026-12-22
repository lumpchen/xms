import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";

/** The browser's own right-click menu (Back, Refresh, Inspect…) means nothing in the app; hidden for now.
 *  Text fields keep theirs so cut/copy/paste stay reachable. Set to false to bring it back. */
const HIDE_CONTEXT_MENU = true;
if (HIDE_CONTEXT_MENU) {
  window.addEventListener("contextmenu", (e) => {
    if (e.target instanceof Element && e.target.closest("input, textarea, [contenteditable=true]")) return;
    e.preventDefault();
  });
}

async function start() {
  // Plain-browser development (no Tauri runtime): use the in-memory mock backend.
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    const { installMock } = await import("./mock");
    installMock();
  }
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
}

void start();
