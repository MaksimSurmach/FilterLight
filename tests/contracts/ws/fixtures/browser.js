const display = document.querySelector("#status");
const launchCode = new URLSearchParams(location.hash.slice(1)).get("launch");
history.replaceState(null, "", location.pathname);

// The fixture blocks the HTML parser during exchange so Chrome's DOM dump
// includes the result on replay. The real UI uses asynchronous fetch.
const exchange = new XMLHttpRequest();
exchange.open("POST", "/api/session", false);
exchange.setRequestHeader("Content-Type", "application/json");
exchange.send(JSON.stringify({ launchCode }));
if (exchange.status === 401) {
  display.textContent = "Launch rejected";
} else if (exchange.status === 200) {
  const { sessionToken } = JSON.parse(exchange.responseText);
  const socket = new WebSocket("ws://" + location.host + "/ws");
  socket.addEventListener("open", () => {
    socket.send(JSON.stringify({ type: "authenticate", sessionToken }));
  });
  socket.addEventListener("message", ({ data }) => {
    const message = JSON.parse(data);
    if (message.type === "authenticated") {
      socket.send(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "config.get" }));
    } else if (message.id === 1 && message.result?.revision === 7) {
      display.textContent = "Authenticated fixture";
      // Confirm to the fake actor that the browser read the response.
      socket.send(JSON.stringify({ jsonrpc: "2.0", id: 2, method: "config.get" }));
    }
  });
}
