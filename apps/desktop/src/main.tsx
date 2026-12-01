import React from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { CrewWidget } from "./components/CrewWidget";
import "./styles.css";
import { IS_REMOTE } from "./remote/mode";
import { restoreZoom } from "./zoom";

// Platform styles (scrollbars, fonts, the phone's drawer) key off this attribute.
if (/Windows/i.test(navigator.userAgent)) document.documentElement.dataset.platform = "windows";
if (IS_REMOTE) {
  document.documentElement.dataset.platform = "android";
  // Some Android WebViews report zero viewport units on the first layout,
  // and the pixel height follows the keyboard opening.
  const fit = () => document.documentElement.style.setProperty("--android-viewport-height", `${window.innerHeight}px`);
  fit();
  window.addEventListener("resize", fit);
}

const container = document.getElementById("root");
if (!container) {
  throw new Error("root element missing");
}
// The crew widget is a second window of this bundle (crew.rs): it shows the
// digest the main window publishes and holds no sessions of its own.
const label = (window as unknown as { __TAURI_INTERNALS__?: { metadata?: { currentWindow?: { label?: string } } } }).__TAURI_INTERNALS__?.metadata?.currentWindow?.label;
// The main window opens at the zoom it was left at; the widget keeps its own size.
if (!IS_REMOTE && label !== "crew") restoreZoom();
createRoot(container).render(
  <React.StrictMode>
    {!IS_REMOTE && label === "crew" ? <CrewWidget /> : <App />}
  </React.StrictMode>,
);
