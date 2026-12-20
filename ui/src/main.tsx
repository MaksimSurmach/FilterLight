import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { SocketClient } from "./api/client";
import {
  consumeLaunchCode,
  exchangeLaunchCode,
  openSocket,
} from "./api/session";
import { App } from "./App";
import "./app.css";

const launchCode = consumeLaunchCode(window.location, window.history);
const client = new SocketClient(openSocket);
const container = document.getElementById("root");

if (container === null) {
  throw new Error("The FilterLight entry point is missing its root element.");
}

createRoot(container).render(
  <StrictMode>
    <App client={client} />
  </StrictMode>,
);

if (launchCode)
  void exchangeLaunchCode(launchCode).then(
    (token) => client.start(token),
    () => client.start(undefined),
  );
else client.start(undefined);
