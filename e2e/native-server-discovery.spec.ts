import { expect, test, type Page } from "@playwright/test";
import { FIREWALL_INFO, MDNS_ADD, missingStatus } from "./helpers/firewall";

/**
 * 段階 2 D2 (terminal connection design §4.4): a shared terminal's
 * connection setting lists the servers found on the LAN while it is open,
 * against a mock host with the wire shapes of `discover.rs`. Choosing a
 * candidate fills the URL only; the serviceId and the fingerprint stay as
 * they were stored (nothing found is trusted; 段階 3 A5: neither is typed,
 * the pairing receives them).
 */
const SERVICE_ID = "0190a0b0-0000-7000-8000-000000000001";
const OTHER_ID = "0190a0b0-0000-7000-8000-0000000000aa";

const candidate = (over: Record<string, unknown> = {}) => ({
  instance: "scada-server-00000001._scada-server._tcp.local.",
  name: "SRV-A",
  serviceId: SERVICE_ID,
  version: "0.37.0",
  proto: "1",
  supported: true,
  port: 8740,
  addresses: ["198.51.100.9", "192.0.2.7", "fe80::1"],
  url: "https://198.51.100.9:8740",
  duplicate: false,
  ...over,
});

async function mockHost(
  page: Page,
  stored: Record<string, unknown>,
  snapshot: Record<string, unknown>,
) {
  await page.addInitScript(
    ({ stored, snapshot, firewall }) => {
      const host = {
        snapshot,
        firewall,
        /** The firewall reads (段階 2 D3), apart from the browse's calls. */
        firewallCalls: [] as string[],
        calls: [] as string[],
        /** The session each start handed out, and the session of each list/stop. */
        started: [] as number[],
        asked: [] as { command: string; session: number }[],
      };
      Object.assign(window, { __serverHost: host });
      Object.defineProperty(window, "__TAURI_INTERNALS__", {
        value: {
          transformCallback: () => 0,
          invoke: async (command: string, args?: Record<string, any>) => {
            switch (command) {
              case "hub_saved_endpoint":
              case "plugin:event|listen":
              case "plugin:event|unlisten":
                return null;
              case "server_terminals":
              case "server_pairings":
                return [];
              case "server_status":
                // A shared terminal not registered yet: both the setting and
                // the registration form are shown.
                return {
                  mode: "shared",
                  state: "disconnected",
                  reason: "not_registered",
                  message: "not registered",
                  target: {
                    url: "https://198.51.100.9:8740",
                    serviceId: "0190a0b0-0000-7000-8000-000000000001",
                  },
                };
              case "server_connection_get":
                return stored;
              case "server_discover_start":
                host.calls.push(command);
                host.started.push(host.started.length + 1);
                return { session: host.started.length, ...host.snapshot };
              case "server_discover_list":
                host.calls.push(command);
                host.asked.push({ command, session: args?.session });
                return { session: args?.session, ...host.snapshot };
              case "server_discover_stop":
                host.calls.push(command);
                host.asked.push({ command, session: args?.session });
                return null;
              case "server_firewall_info":
                host.firewallCalls.push(command);
                return host.firewall.info;
              case "server_firewall_status":
                host.firewallCalls.push(command);
                return host.firewall.status;
            }
            throw new Error(`Unexpected command: ${command}`);
          },
        },
      });
    },
    {
      stored,
      snapshot,
      firewall: { info: FIREWALL_INFO, status: missingStatus() },
    },
  );
}

async function setSnapshot(page: Page, snapshot: Record<string, unknown>) {
  await page.evaluate((snapshot) => {
    (window as any).__serverHost.snapshot = snapshot;
  }, snapshot);
}

const calls = (page: Page) =>
  page.evaluate(() => (window as any).__serverHost.calls as string[]);

async function openSetting(page: Page) {
  await page.goto("/");
  await page.locator(".app-header [data-server-entry]").click();
  return page.locator("[data-server-status-window]");
}

test("a found server fills the URL only, and a duplicate or unsupported one is marked", async ({
  page,
}) => {
  await mockHost(
    page,
    { setting: { mode: "local" } },
    {
      state: "browsing",
      interfaces: 1,
      candidates: [
        candidate({ duplicate: true }),
        candidate({
          instance: "scada-server-000000aa._scada-server._tcp.local.",
          name: "SRV-B",
          serviceId: SERVICE_ID,
          addresses: ["192.0.2.8"],
          url: "https://192.0.2.8:8740",
          duplicate: true,
        }),
        candidate({
          instance: "scada-server-000000bb._scada-server._tcp.local.",
          name: "SRV-NEXT",
          serviceId: OTHER_ID,
          proto: "2",
          supported: false,
          addresses: ["192.0.2.9"],
          url: "https://192.0.2.9:8740",
        }),
      ],
    },
  );
  const win = await openSetting(page);
  const form = win.locator("[data-server-setting]");
  // Local: no browse.
  await expect(form.locator("[data-server-mode-local]")).toBeChecked();
  await expect(form.locator("[data-server-discovery]")).toHaveCount(0);
  expect(await calls(page)).toEqual([]);

  await form.locator("[data-server-mode-shared]").check();
  const found = form.locator("[data-server-candidate]");
  await expect(found).toHaveCount(3);
  const a = found.nth(0);
  await expect(a.locator("[data-server-candidate-name]")).toHaveText("SRV-A");
  await expect(a.locator("[data-server-candidate-url]")).toHaveText(
    "https://198.51.100.9:8740",
  );
  await expect(a.locator("[data-server-candidate-service-id]")).toHaveText(
    SERVICE_ID,
  );
  await expect(a.locator("[data-server-candidate-addresses]")).toContainText(
    "192.0.2.7, fe80::1",
  );
  await expect(a.locator("[data-server-candidate-duplicate]")).toHaveText(
    "同じ ID の server が複数見えます（写した VM などの取り違えに注意）。",
  );
  await expect(a.locator("[data-server-candidate-registered]")).toHaveCount(0);
  const next = found.nth(2);
  await expect(next.locator("[data-server-candidate-unsupported]")).toHaveText(
    "対応していない版（proto 2）",
  );
  await expect(next.locator("[data-server-candidate-duplicate]")).toHaveCount(
    0,
  );
  await expect(next.locator("[data-server-candidate-choose]")).toBeDisabled();

  await a.locator("[data-server-candidate-choose]").click();
  await expect(form.locator("[data-server-url]")).toHaveValue(
    "https://198.51.100.9:8740",
  );
  // Nothing else is taken from the answer: no serviceId nor fingerprint is
  // shown for this unregistered terminal, and no field takes one.
  await expect(form.locator("[data-server-setting-pinned]")).toHaveCount(0);
  await expect(form.locator("[data-server-service-id-input]")).toHaveCount(0);
  await expect(form.locator("[data-server-fingerprint-input]")).toHaveCount(0);
  await expect(win.locator("[data-server-register-code]")).toHaveCount(0);

  // A goodbye takes the candidate away.
  await setSnapshot(page, {
    state: "browsing",
    interfaces: 1,
    candidates: [],
  });
  await expect(found).toHaveCount(0);
  await expect(form.locator("[data-server-discovery-state]")).toHaveText(
    "見つかりません。同じ網か、防火壁を確かめるか、URL を手で入れてください。",
  );

  // Back to local, the browse stops; closing stops it too.
  await form.locator("[data-server-mode-local]").check();
  await expect(form.locator("[data-server-discovery]")).toHaveCount(0);
  await expect.poll(() => calls(page)).toContain("server_discover_stop");
  await form.locator("[data-server-mode-shared]").check();
  await expect(form.locator("[data-server-discovery]")).toBeVisible();
  const before = (await calls(page)).filter(
    (c) => c === "server_discover_stop",
  ).length;
  await page.keyboard.press("Escape");
  await expect(win).toHaveCount(0);
  await expect
    .poll(
      async () =>
        (await calls(page)).filter((c) => c === "server_discover_stop").length,
    )
    .toBe(before + 1);
  // Every list and stop carries the session the last start answered.
  const { started, asked } = await page.evaluate(() => {
    const host = (window as any).__serverHost;
    return { started: host.started as number[], asked: host.asked as any[] };
  });
  expect(started.length).toBeGreaterThan(1);
  expect(asked.length).toBeGreaterThan(0);
  for (const a of asked) {
    expect(started).toContain(a.session);
  }
  expect(asked[asked.length - 1]).toEqual({
    command: "server_discover_stop",
    session: started[started.length - 1],
  });
  const after = (await calls(page)).length;
  await page.waitForTimeout(1500);
  expect((await calls(page)).length).toBe(after);
});

test("the saved server is marked registered and a changed URL is told, not written", async ({
  page,
}) => {
  await mockHost(
    page,
    {
      setting: {
        mode: "shared",
        url: "https://203.0.113.5:8740",
        serviceId: SERVICE_ID,
        certificateFingerprint: Array(32).fill("AB").join(":"),
      },
    },
    { state: "browsing", interfaces: 1, candidates: [candidate()] },
  );
  const win = await openSetting(page);
  const form = win.locator("[data-server-setting]");
  const a = form.locator("[data-server-candidate]");
  await expect(a.locator("[data-server-candidate-registered]")).toHaveText(
    "登録済み",
  );
  await expect(a.locator("[data-server-candidate-url-changed]")).toContainText(
    "保存済みの URL（https://203.0.113.5:8740）と違います",
  );
  // Not written by itself.
  await expect(form.locator("[data-server-url]")).toHaveValue(
    "https://203.0.113.5:8740",
  );
  await a.locator("[data-server-candidate-choose]").click();
  await expect(form.locator("[data-server-url]")).toHaveValue(
    "https://198.51.100.9:8740",
  );
  // The saved serviceId and fingerprint stay as they were (read-only).
  await expect(form.locator("[data-server-setting-service-id]")).toHaveText(
    SERVICE_ID,
  );
  await expect(form.locator("[data-server-setting-fingerprint]")).toHaveText(
    Array(32).fill("AB").join(":"),
  );
});

test("on Public networks only it does not browse and asks for the URL", async ({
  page,
}) => {
  await mockHost(
    page,
    { setting: { mode: "local" } },
    { state: "public_only", candidates: [] },
  );
  const win = await openSetting(page);
  const form = win.locator("[data-server-setting]");
  await form.locator("[data-server-mode-shared]").check();
  await expect(form.locator("[data-server-discovery-state]")).toHaveText(
    "パブリックの網では探しません。URL を手で入れてください。",
  );
  await expect(form.locator("[data-server-candidate]")).toHaveCount(0);
  // The URL can still be typed.
  await form.locator("[data-server-url]").fill("https://192.0.2.10:8740");
  await expect(form.locator("[data-server-url]")).toHaveValue(
    "https://192.0.2.10:8740",
  );
});

test("with no server found, the setting leads to the mDNS firewall rule (段階 2 D3)", async ({
  page,
}) => {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await mockHost(
    page,
    { setting: { mode: "local" } },
    { state: "browsing", interfaces: 1, candidates: [] },
  );
  const win = await openSetting(page);
  const form = win.locator("[data-server-setting]");
  await form.locator("[data-server-mode-shared]").check();
  await expect(form.locator("[data-server-discovery-state]")).toHaveText(
    "見つかりません。同じ網か、防火壁を確かめるか、URL を手で入れてください。",
  );
  // Nothing is read until the guide is opened.
  const firewallCalls = () =>
    page.evaluate(() => (window as any).__serverHost.firewallCalls as string[]);
  expect(await firewallCalls()).toEqual([]);

  await form.locator("[data-server-discovery-firewall-open]").click();
  const panel = form.locator('[data-firewall-panel="terminal"]');
  await expect(panel).toBeVisible();
  // A terminal does not listen: the mDNS rule only.
  await expect(panel.locator("[data-firewall-rule]")).toHaveCount(1);
  const rule = panel.locator('[data-firewall-rule="mdns"]');
  await expect(rule.locator("[data-firewall-rule-name]")).toHaveText(
    "dev.tyaro.banto-scada.lan.udp.mdns",
  );
  await expect(rule.locator("[data-firewall-rule-port]")).toHaveText("5353");
  await expect(rule.locator("[data-firewall-rule-profiles]")).toHaveText(
    "プライベート・ドメイン（パブリックは含めない）",
  );
  await expect(rule.locator("[data-firewall-rule-state]")).toHaveText(
    "規則がありません。",
  );
  await expect(rule.locator("[data-firewall-add-command]")).toHaveText(
    MDNS_ADD,
  );
  await rule.locator("[data-firewall-copy-add]").click();
  await expect(rule.locator("[data-firewall-copied]")).toHaveText(
    "コピーしました",
  );
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
    MDNS_ADD,
  );
  // 規則が無いので削除は要らない: コピーできず理由が出る。
  await expect(rule.locator("[data-firewall-copy-remove]")).toBeDisabled();
  await expect(rule.locator("[data-firewall-remove-blocked]")).toHaveText(
    "規則がないので、削除は要りません。",
  );
  expect(await firewallCalls()).toEqual([
    "server_firewall_info",
    "server_firewall_status",
  ]);
  // The lead goes away while the guide is open.
  await expect(
    form.locator("[data-server-discovery-firewall-open]"),
  ).toHaveCount(0);
});
