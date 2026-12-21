// @vitest-environment happy-dom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { MemoryCore } from "../testing/memory-core";
import { Targets } from "./Targets";

afterEach(cleanup);

function setup(lighting = false) {
  const core = new MemoryCore();
  render(
    <Targets
      lighting={lighting}
      config={core.config}
      mode="LogOnly"
      targets={[]}
      manifests={[]}
      actions={{
        client: core,
        can: () => true,
        enabled: true,
        refresh: () => core.call("config.get", {}),
      }}
    />,
  );
  return core;
}

function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

test("WLED asks for a local address and saves only an explicitly selected controller", async () => {
  const core = setup();
  fireEvent.change(screen.getByLabelText("Integration"), {
    target: { value: "wled" },
  });
  fireEvent.change(screen.getByLabelText("Name"), {
    target: { value: "Desk strip" },
  });
  fireEvent.change(screen.getByLabelText("Target ID"), {
    target: { value: "desk-strip" },
  });
  click("Find WLED");
  await screen.findByText("http://192.168.10.9:80");
  expect(screen.getByLabelText("WLED IPv4 address")).toHaveProperty(
    "value",
    "",
  );
  expect(screen.queryByLabelText("Access token")).toBeNull();
  expect(core.calls).toEqual([
    { method: "discovery.scan", params: { service: "wled" } },
  ]);
  click("Use address");
  expect(screen.getByLabelText("WLED IPv4 address")).toHaveProperty(
    "value",
    "192.168.10.9",
  );
  click("Save target");
  await screen.findByText("Target saved.");
  expect(core.config.targets).toEqual([
    {
      id: "desk-strip",
      name: "Desk strip",
      plugin: "wled",
      config: { address: "192.168.10.9" },
    },
  ]);
  expect(
    core.calls.some(
      ({ method }) =>
        method === "secrets.set" || method === "plugins.testAction",
    ),
  ).toBe(false);
});

test("Hue discovery gives bridge setup guidance and leaves the Home Assistant endpoint alone", async () => {
  const core = setup(true);
  click("Advanced · WLED and other integrations");
  fireEvent.change(screen.getByLabelText("Integration"), {
    target: { value: "home-assistant" },
  });
  fireEvent.click(screen.getByText("Set up a Philips Hue bridge"));
  click("Find Hue bridges");
  await screen.findByText("http://192.168.10.10:80");
  expect(
    screen.getByText(/Add the bridge in Home Assistant and look/),
  ).toBeDefined();
  expect(screen.getByLabelText("Home Assistant endpoint")).toHaveProperty(
    "value",
    "",
  );
  expect(screen.queryByRole("button", { name: "Use address" })).toBeNull();
  expect(core.calls).toEqual([
    { method: "discovery.scan", params: { service: "hue" } },
  ]);
});

test("guided setup saves the first bound alert directly without a live command", async () => {
  const core = new MemoryCore(true);
  core.config.pipelines = [];
  render(
    <Targets
      lighting
      config={core.config}
      mode="Live"
      targets={[]}
      manifests={await core.call("plugins.list", {})}
      actions={{
        client: core,
        can: () => true,
        enabled: true,
        refresh: async () => core.config,
      }}
    />,
  );
  click("Find lights");
  await screen.findByText("MiBoxer Desk");
  click("Edit LED · MiBoxer Desk");
  click("Apply to pipeline");
  click("Save and enable");
  await screen.findByText(/Alert saved/);
  expect(core.config.pipelines).toMatchObject([
    {
      enabled: true,
      trigger: { game: "poe1", type: "drop", name: [expect.any(String)] },
      actions: [
        {
          target: "ha-fixture",
          action: "led_flash",
          params: { entityId: "light.desk_strip" },
        },
      ],
    },
  ]);
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});

test.each([
  ["cancelled", "Sign-in cancelled. Try again with the same server."],
  ["timeout", "Sign-in timed out. Start sign-in again."],
  [
    "unavailable",
    "Sign-in is unavailable. Check your server address and try again.",
  ],
  [
    "unsupported",
    "Browser sign-in is unsupported. Use an access token under Advanced.",
  ],
  ["failed", "Sign-in failed. Check your server address and try again."],
])(
  "browser login %s preserves the confirmed address and safely retries",
  async (failure, message) => {
    const core = setup(true);
    core.loginError = failure;
    click("Enter address manually");
    fireEvent.change(screen.getByLabelText("Address"), {
      target: { value: "homeassistant.local" },
    });
    expect(screen.getByLabelText("Port")).toHaveProperty("value", "8123");
    fireEvent.click(screen.getByLabelText("Use HTTPS"));
    click("Review address");
    expect(screen.getByText("https://homeassistant.local:8123")).toBeDefined();
    expect(screen.queryByText(/HTTP is unencrypted/)).toBeNull();
    expect(core.calls).toEqual([]);
    click("Sign in with Home Assistant");
    await screen.findByText(message);
    expect(core.calls).toEqual([
      {
        method: "ha.login",
        params: { url: "https://homeassistant.local:8123" },
      },
    ]);
    core.loginError = undefined;
    click("Sign in with Home Assistant");
    await screen.findByText("Target saved.");
    expect(core.config.targets[0]?.config.url).toBe(
      "https://homeassistant.local:8123",
    );
  },
);

test("changing the confirmed server discards any pending token and saves only the new reference", async () => {
  const core = setup(true);
  click("Enter address manually");
  const change = (value: string) =>
    fireEvent.change(screen.getByLabelText("Address"), { target: { value } });
  for (const invalid of [
    "https://user@home.local",
    "https://home.local/?token=example",
    "ftp://home.local",
    "https://home.local:65536",
    "https://home.local/#example",
  ]) {
    change(invalid);
    expect(
      screen.getByRole("button", { name: "Review address" }),
    ).toHaveProperty("disabled", true);
  }
  change("192.168.10.2");
  click("Review address");
  expect(
    screen.getByText("HTTP is unencrypted. Use a trusted network or HTTPS."),
  ).toBeDefined();
  fireEvent.click(screen.getByText("Advanced · Use an access token"));
  fireEvent.change(screen.getByLabelText("Access token"), {
    target: { value: "old-credential" },
  });
  click("Back");
  change("  https://home.example.test/  ");
  click("Review address");
  fireEvent.click(screen.getByText("Advanced · Use an access token"));
  expect(screen.getByLabelText("Access token")).toHaveProperty("value", "");
  expect(core.calls).toEqual([]);
  fireEvent.change(screen.getByLabelText("Access token"), {
    target: { value: "new-credential" },
  });
  click("Save and find devices");
  await screen.findByText("Target saved.");
  expect(core.calls.map((c) => c.method)).toEqual([
    "secrets.set",
    "config.validate",
    "config.patch",
    "config.get",
  ]);
  expect(core.config.targets[0]).toMatchObject({
    config: { url: "https://home.example.test/" },
    secrets: { token: "secret://targets/mock/v1" },
  });
  expect(JSON.stringify(core.config)).not.toContain("new-credential");
});

test.each([
  ["empty", "No devices found"],
  ["unavailable", "Network search unavailable"],
  ["noNetwork", "No private network available"],
])("search %s retains manual setup", async (status, message) => {
  const core = setup(true);
  core.servers = [];
  core.wledServers = [];
  core.hueServers = [];
  core.scanStatus = status;
  click("Scan network");
  await screen.findByText(message);
  click("Enter address manually");
  expect(screen.getByLabelText("Address")).toBeDefined();
  expect(core.calls).toEqual([
    { method: "discovery.scan", params: { service: "all" } },
  ]);
});

test("choosing a WLED announcement prefills an editable target without connecting", async () => {
  const core = setup(true);
  click("Scan network");
  await screen.findByText("Desk controller");
  click("Set up WLED");
  expect(screen.getByLabelText("WLED IPv4 address")).toHaveProperty(
    "value",
    "192.168.10.9",
  );
  expect(core.calls.map((c) => c.method)).toEqual(["discovery.scan"]);
});
test("an explicit port in the address overrides the default and allows HTTPS", async () => {
  const core = setup(true);
  click("Enter address manually");
  fireEvent.change(screen.getByLabelText("Address"), {
    target: { value: "192.168.10.11:8443" },
  });
  expect(screen.queryByLabelText("Port")).toBeNull();
  fireEvent.click(screen.getByLabelText("Use HTTPS"));
  click("Review address");
  expect(screen.getByText("https://192.168.10.11:8443")).toBeDefined();
  click("Sign in with Home Assistant");
  await screen.findByText("Target saved.");
  expect(core.config.targets[0]?.config.url).toBe("https://192.168.10.11:8443");
});
test("network search allows a retry ten seconds after launch", async () => {
  vi.useFakeTimers();
  try {
    setup(true);
    await act(async () => click("Scan network"));
    const repeat = screen.getByRole("button", { name: "Scan again" });
    act(() => {
      vi.advanceTimersByTime(9999);
    });
    expect(repeat).toHaveProperty("disabled", true);
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(repeat).toHaveProperty("disabled", false);
  } finally {
    vi.useRealTimers();
  }
});
