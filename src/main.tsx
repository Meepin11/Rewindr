import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { Banner } from "./Banner";
import { applyTheme } from "./lib/theme";
import "./index.css";

// Native-feeling app: no browser context menu except where we provide our own.
window.addEventListener("contextmenu", (e) => {
  const t = e.target as HTMLElement;
  if (!(t instanceof HTMLInputElement) && !(t instanceof HTMLTextAreaElement)) e.preventDefault();
});

const params = new URLSearchParams(location.search);
const isBanner = params.has("overlay");
if (isBanner) {
  applyTheme(params.get("theme"));
  document.documentElement.style.background = "transparent";
  document.body.style.background = "transparent";
}

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>{isBanner ? <Banner /> : <App />}</React.StrictMode>,
);
