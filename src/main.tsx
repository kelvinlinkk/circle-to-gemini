import React from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import OverlayApp from "./components/OverlayApp";
import PanelApp from "./components/PanelApp";
import "./index.css";

const label = getCurrentWebviewWindow().label;

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {label === "overlay" ? <OverlayApp /> : <PanelApp />}
  </React.StrictMode>
);
