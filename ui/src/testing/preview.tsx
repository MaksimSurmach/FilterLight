import { createRoot } from "react-dom/client";
import { App } from "../App";
import "../app.css";
import { MemoryCore } from "./memory-core";

const root = document.getElementById("root");
if (import.meta.env.DEV && root) {
  const started = !new URLSearchParams(location.search).has("first-run");
  createRoot(root).render(<App client={new MemoryCore(started)} />);
}
