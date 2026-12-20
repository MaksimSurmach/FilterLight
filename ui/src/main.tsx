import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";

const container = document.getElementById("root");

if (container === null) {
  throw new Error("The FilterLight entry point is missing its root element.");
}

createRoot(container).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
