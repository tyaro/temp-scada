import { expect, test, type Page } from "@playwright/test";
import { FIREWALL_INFO, TCP_ADD, TCP_REMOVE } from "./helpers/firewall";

/**
 * The terminals of the scada-server in the desktop windows (S9b-3b2,
 * scada-server core design §3-6, §3-12) against a mock host with the wire
 * shapes of `server.rs` / `launch.rs`: the server terminal lists, issues a
 * code and revokes; a shared terminal registers; the header follows the
 * host's `server_status_changed` event without the window open (#486 owner).
 * S9b-4b2: the server terminal's LAN listener and certificate fingerprint,
 * and a shared terminal refused for a wrong certificate.
 */
const SERVICE_ID = "0190a0b0-0000-7000-8000-000000000001";

type Status = Record<string, unknown>;

async function mockHost(page: Page, initial: Status) {
  await page.addInitScript(
    ({ initial, serviceId, firewallInfo }) => {
      const callbacks = new Map<number, (event: unknown) => void>();
      const listeners = new Map<number, { event: string; handler: number }>();
      let nextId = 0;
      const host = {
        browserMode: "loginRequired",
        /** The person closed the save dialog of the CA certificate. */
        exportCancelled: false,
        exportAnswer: null as unknown,
        status: initial as Record<string, unknown>,
        terminals: [] as Record<string, unknown>[],
        relayRecords: [] as Record<string, unknown>[],
        /** 段階 3 A3: the pairings `server_pairings` answers. */
        pairings: [] as Record<string, unknown>[],
        /** What `server_terminal_revoke` answers (#527 owner). */
        revocation: { logged: true, settlesAtStart: false } as unknown,
        /**
         * #530 owner: what `server_terminal_revoke` throws instead, and
         * whether the server revoked before the answer was lost.
         */
        revokeError: null as unknown,
        revokeApplies: false,
        /** #530 owner: hold the next `server_terminals` answer until released. */
        holdNextTerminals: false,
        holdRevoke: false,
        releaseRevoke: null as null | (() => void),
        releaseTerminals: null as null | (() => void),
        /** #530 Codex: what `server_pairings` throws instead. */
        pairingsError: null as unknown,
        calls: [] as [string, unknown][],
        lanSetError: null as unknown,
        lanListenError: false,
        /** #480 P6b-2a: the alarm server setting and the mirror's state. */
        alarmSetting: {
          alarmSource: "provisional",
          keyStored: false,
        } as Record<string, unknown>,
        alarmState: "not_configured",
        alarmSaves: 0,
        /** #480 P6b-2a review: the TLS the detail says, a status read that
         * fails, and status reads held (answered later as they were). */
        alarmTls: null as unknown,
        alarmStatusError: null as unknown,
        holdAlarmStatus: false,
        releaseAlarmStatus: [] as (() => void)[],
        /** #480 P6b-2a review: the re-apply's error, and the state after it. */
        alarmReapplyError: null as unknown,
        alarmStateAfterReapply: "live",
        /** 段階 2 D3: the firewall rules' state the read answers. */
        firewallStatus: [] as Record<string, unknown>[],
        fingerprints: 0,
        fingerprint() {
          host.fingerprints += 1;
          return Array(32)
            .fill(String(host.fingerprints).padStart(2, "0"))
            .join(":");
        },
        /** #480 P6b-5b: the provisional Engine's gate and the switch's answers. */
        gate: ((window as any).__initialGate ?? null) as unknown,
        recheckAnswer: null as unknown,
        /** Who is logged in; `setup`: initial setup, login-free. */
        role: ((window as any).__role ?? "setup") as string,
        resolves: 0,
        browserModeError: null as unknown,
        switchRefusal: null as unknown,
        revertError: null as unknown,
        fire(event: string, payload: unknown) {
          for (const [id, l] of listeners)
            if (l.event === event)
              callbacks.get(l.handler)?.({ event, id, payload });
        },
        emit() {
          for (const [id, l] of listeners)
            if (l.event === "server_status_changed")
              callbacks.get(l.handler)?.({
                event: l.event,
                id,
                payload: null,
              });
        },
      };
      Object.assign(window, { __serverHost: host });
      Object.defineProperty(window, "__TAURI_INTERNALS__", {
        value: {
          transformCallback(callback: (event: unknown) => void) {
            const id = ++nextId;
            callbacks.set(id, callback);
            return id;
          },
          invoke: async (command: string, args?: Record<string, any>) => {
            switch (command) {
              case "plugin:event|listen": {
                const id = ++nextId;
                listeners.set(id, {
                  event: args!.event,
                  handler: args!.handler,
                });
                return id;
              }
              case "plugin:event|unlisten":
              case "hub_saved_endpoint":
                return null;
              case "auth_phase":
                return {
                  phase: host.role === "setup" ? "initializing" : "operational",
                  authDisabled: host.role === "setup",
                  hasAdmin: host.role !== "setup",
                };
              case "auth_resolve":
                host.resolves += 1;
                return {
                  identity:
                    host.role === "nobody"
                      ? null
                      : {
                          id: 1,
                          name: "tester",
                          role: host.role === "setup" ? "admin" : host.role,
                        },
                  kind: host.role === "setup" ? "local" : "account",
                  checked: 1,
                  current: 1,
                  stale: false,
                };
              case "server_status":
                return host.status;
              case "server_connection_get":
                return {
                  setting:
                    host.status.mode === "shared"
                      ? {
                          mode: "shared",
                          url: "http://127.0.0.1:8731",
                          serviceId,
                        }
                      : { mode: "local" },
                };
              case "server_browser_mode":
                host.calls.push([command, args]);
                if (args?.setting && host.browserModeError)
                  throw host.browserModeError;
                if (args?.setting) host.browserMode = String(args.setting);
                return host.browserMode;
              case "server_identity_preview":
                host.calls.push([command, args]);
                return { json: args!.draft, account: serviceId + "/digest" };
              case "server_terminals": {
                host.calls.push([command, null]);
                const answer = structuredClone(host.terminals);
                // #530 owner: hold this read's (then current) answer back.
                if (host.holdNextTerminals) {
                  host.holdNextTerminals = false;
                  return new Promise((resolve) => {
                    host.releaseTerminals = () => resolve(answer);
                  });
                }
                return answer;
              }
              case "server_relay_records":
                host.calls.push([command, args]);
                return structuredClone(host.relayRecords);
              case "server_terminal_revoke": {
                host.calls.push([command, args]);
                const t = host.terminals.find((t) => t.id === args!.id);
                if (t && (!host.revokeError || host.revokeApplies)) {
                  t.revokedAtMs = Date.now();
                  t.connections = 0;
                }
                // #530 owner: hold the revocation's answer until released.
                if (host.holdRevoke) {
                  host.holdRevoke = false;
                  return new Promise((resolve, reject) => {
                    host.releaseRevoke = () =>
                      host.revokeError
                        ? reject(host.revokeError)
                        : resolve(host.revocation);
                  });
                }
                if (host.revokeError) throw host.revokeError;
                return host.revocation;
              }
              case "server_pairings":
                host.calls.push([command, null]);
                if (host.pairingsError) throw host.pairingsError;
                return structuredClone(host.pairings);
              case "server_pairing_approve":
              case "server_pairing_refuse": {
                host.calls.push([command, args]);
                // The core acts on the named pairing only.
                const index = host.pairings.findIndex(
                  (p) => p.pairingId === args!.pairingId,
                );
                if (index < 0)
                  throw { code: "pairing_unknown", message: "unknown" };
                if (command === "server_pairing_approve")
                  host.pairings[index].state = "approved";
                else host.pairings.splice(index, 1);
                setTimeout(() => host.emit());
                return null;
              }
              case "server_lan_set": {
                host.calls.push([command, args]);
                if (host.lanSetError) throw host.lanSetError;
                const s = args!.setting;
                const lan = host.status.lan as Record<string, unknown>;
                const fingerprint = s.enabled
                  ? ((lan.certificateFingerprint as string | undefined) ??
                    host.fingerprint())
                  : undefined;
                const applied = !s.enabled
                  ? {}
                  : host.lanListenError
                    ? {
                        certificateFingerprint: fingerprint,
                        listenError: {
                          code: "listen_failed",
                          message: "address in use",
                        },
                      }
                    : {
                        url: `https://${s.address}:${s.port}`,
                        certificateFingerprint: fingerprint,
                      };
                host.status = { ...host.status, lan: { ...s, ...applied } };
                setTimeout(() => host.emit());
                return applied;
              }
              case "server_lan_certificate_regenerate": {
                host.calls.push([command, null]);
                const fingerprint = host.fingerprint();
                // The host retries listening after regenerating.
                const { listenError: _gone, ...rest } = host.status
                  .lan as Record<string, unknown>;
                host.status = {
                  ...host.status,
                  lan: {
                    ...rest,
                    url: `https://${rest.address}:${rest.port}`,
                    certificateFingerprint: fingerprint,
                  },
                };
                setTimeout(() => host.emit());
                return fingerprint;
              }
              case "server_browser_ca_export":
                host.calls.push([command, null]);
                if (host.exportCancelled) return { status: "cancelled" };
                if (host.exportAnswer) return host.exportAnswer;
                return {
                  status: "saved",
                  fileName: "scada-0a1b2c3d-ca.cer",
                  caFingerprint: (host.status.lan as any).browser.caFingerprint,
                };
              case "server_browser_ca_regenerate": {
                host.calls.push([command, null]);
                const caFingerprint = host.fingerprint();
                const lan = host.status.lan as Record<string, any>;
                host.status = {
                  ...host.status,
                  lan: {
                    ...lan,
                    browser: {
                      url: "https://scada-0a1b2c3d.local:8740/browser",
                      caNotAfter: 4102444800,
                      caFingerprint,
                    },
                  },
                };
                setTimeout(() => host.emit());
                return caFingerprint;
              }
              case "server_alarm_setting_get":
                return structuredClone(host.alarmSetting);
              case "server_alarm_server_save": {
                host.calls.push([command, args]);
                if (!String(args!.url).startsWith("http://127.0.0.1"))
                  throw { code: "invalid_setting", message: "refused" };
                host.alarmSaves += 1;
                host.alarmSetting = {
                  alarmSource: host.alarmSetting.alarmSource,
                  server: {
                    url: args!.url,
                    connectionId: `0190a0b0-0000-7000-8000-00000000c00${host.alarmSaves}`,
                  },
                  keyStored: true,
                };
                host.alarmState = "awaiting_snapshot";
                return structuredClone(host.alarmSetting);
              }
              case "server_alarm_server_remove":
                host.calls.push([command, null]);
                host.alarmSetting = {
                  alarmSource: host.alarmSetting.alarmSource,
                  keyStored: false,
                };
                host.alarmState = "not_configured";
                return structuredClone(host.alarmSetting);
              case "server_alarm_server_reapply":
                host.calls.push([command, null]);
                if (host.alarmReapplyError) throw host.alarmReapplyError;
                host.alarmState = host.alarmStateAfterReapply;
                return null;
              case "server_alarm_snapshot":
                // Only the gate is read here (the feed stays provisional).
                if (!host.gate)
                  throw new Error(`Unexpected command: ${command}`);
                return {
                  source: null,
                  status: null,
                  connected: false,
                  current: false,
                  awaiting: null,
                  error: null,
                  mirror: null,
                  buzzer: "quiet",
                  buzzerSound: null,
                  gate: host.gate,
                };
              case "server_alarm_gate_recheck":
                host.calls.push([command, null]);
                if (host.recheckAnswer) host.gate = host.recheckAnswer;
                // The host publishes the status before it answers.
                host.fire("server_alarm_gate", host.gate);
                return host.gate;
              case "server_alarm_source_revert":
                host.calls.push([command, null]);
                if (host.revertError) throw host.revertError;
                host.alarmSetting = {
                  ...host.alarmSetting,
                  alarmSource: "provisional",
                };
                host.gate = {
                  gate: "running",
                  switchPending: false,
                  reason: null,
                };
                host.fire("server_alarm_gate", host.gate);
                return structuredClone(host.alarmSetting);
              case "server_alarm_source_set":
                host.calls.push([command, args]);
                if (host.switchRefusal) throw host.switchRefusal;
                host.alarmSetting = {
                  ...host.alarmSetting,
                  alarmSource: args!.source,
                };
                return structuredClone(host.alarmSetting);
              case "server_alarm_status": {
                const server = host.alarmSetting.server as
                  { connectionId: string } | undefined;
                const answer = {
                  mirror: {
                    instanceId: "0190a0b0-0000-7000-8000-000000000002",
                    mirrorGeneration: 0,
                    connectionId: server?.connectionId ?? null,
                    state: host.alarmState,
                    hasMirror: false,
                    current: false,
                    lastReceivedMs: null,
                    reason: null,
                  },
                  detail: host.alarmTls
                    ? { version: "1", hubId: null, tls: host.alarmTls }
                    : null,
                  detailError: null,
                  connectionId: server?.connectionId ?? null,
                };
                if (host.holdAlarmStatus)
                  return new Promise((resolve) =>
                    host.releaseAlarmStatus.push(() => resolve(answer)),
                  );
                if (host.alarmStatusError) throw host.alarmStatusError;
                return answer;
              }
              case "server_firewall_info":
                host.calls.push([command, null]);
                return firewallInfo;
              case "server_firewall_status":
                host.calls.push([command, null]);
                return structuredClone(host.firewallStatus);
            }
            throw new Error(`Unexpected command: ${command}`);
          },
        },
      });
    },
    { initial, serviceId: SERVICE_ID, firewallInfo: FIREWALL_INFO },
  );
  await page.goto("/");
}

const embedded: Status = {
  mode: "local",
  state: "embedded",
  server: {
    serviceId: SERVICE_ID,
    instanceId: "0190a0b0-0000-7000-8000-000000000002",
    version: "0.37.0",
    uptimeMs: 5000,
    phase: "commissioning",
    listen: ["http://127.0.0.1:8731"],
  },
  lan: { enabled: false, address: "0.0.0.0", port: 8740 },
};

const sharedTarget = { url: "http://127.0.0.1:8731", serviceId: SERVICE_ID };

const shared = (reason: string): Status => ({
  mode: "shared",
  state: "disconnected",
  reason,
  message: reason,
  target: sharedTarget,
});

/** Changes the mock host and sends its change event. */
async function hostChanges(page: Page, change: string) {
  await page.evaluate((change) => {
    const host = (window as any).__serverHost;
    new Function("host", change)(host);
    host.emit();
  }, change);
}

const calls = (page: Page) =>
  page.evaluate(() => (window as any).__serverHost.calls as [string, any][]);

test("browser operation requires explicit local opt-in and can return to login", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  await win.getByText("ブラウザ運転のログイン設定").click();
  const check = win.getByLabel("ログインなしで全運転操作を許可する");
  const save = win.getByRole("button", { name: "ログイン設定を保存" });
  await expect(check).not.toBeChecked();
  await expect(save).toBeDisabled();
  await check.check();
  await expect(win.getByText(/現場のブザー/)).toBeVisible();
  await expect(
    win.getByText(/保存済みの設定は「個人ログイン必須」/),
  ).toBeVisible();
  await save.click();
  await expect(
    win.getByText(/保存済みの設定は「ログインなしで全操作」/),
  ).toBeVisible();
  await check.uncheck();
  await save.click();
  await expect(
    win.getByText(/保存済みの設定は「個人ログイン必須」/),
  ).toBeVisible();
  expect(
    (await calls(page))
      .filter(([name]) => name === "server_browser_mode")
      .map(([, args]) => args.setting),
  ).toEqual([undefined, "fullOperationWithoutLogin", "loginRequired"]);
});

test("offline identity preview requires active terminals and invalidates edits", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.locator(".app-header [data-server-entry]").click();
  await hostChanges(
    page,
    `host.terminals.push({id:"active",name:"端末A",registeredAtMs:10,connections:0},{id:"old",name:"端末B",registeredAtMs:10,revokedAtMs:20,connections:0});`,
  );
  const win = page.locator("[data-server-status-window]");
  await win.getByText("共通認証の参加設定を作成・更新").click();
  await win.getByText("既存の設定を読み込む").click();
  const draft = {
    origin: "https://hub",
    issuer: "iss",
    audience: "scada:123",
    publicKey: "public",
    signedKeys: "signed",
    certificatePem: "pem",
    viewerTerminals: ["old"],
  };
  await win
    .getByLabel("scada-identity.json の内容")
    .fill(JSON.stringify(draft));
  await win.getByText("入力欄に反映").click();
  await win.getByLabel("TLS 証明書の指紋", { exact: true }).fill("tls");
  await win.getByLabel("公開鍵の指紋", { exact: true }).fill("key");
  const verify = win.getByText("参加設定を検証");
  await expect(verify).toBeDisabled();
  await win.getByText("確認できない端末を外す").click();
  await win.getByLabel("端末A（active）").check();
  await verify.click();
  const output = win.getByLabel("scada-identity.json（検証済み）");
  await expect(output).toHaveValue(
    JSON.stringify({ ...draft, viewerTerminals: ["active"] }),
  );
  await win.getByLabel("公開鍵の指紋", { exact: true }).fill("changed");
  await expect(output).toHaveCount(0);
});

test("the server terminal lists terminals and revokes after confirming, with no enrollment code (段階 3 A5)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  const list = win.locator("[data-server-terminals]");
  await expect(list.locator("[data-server-terminals-empty]")).toBeVisible();

  // A terminal registers and subscribes: the open window reads the list again.
  await hostChanges(
    page,
    `host.terminals.push({ id: "t-b", name: "B 端末", registeredAtMs: Date.now(), revokedAtMs: null, connections: 1 });`,
  );
  const row = list.locator('[data-server-terminal="t-b"]');
  await expect(row.locator("[data-server-terminal-state]")).toHaveText(
    "接続中",
  );

  // Terminals register by a pairing only: no code is issued here.
  await expect(win.locator("[data-server-enrollment]")).toHaveCount(0);
  await expect(win.locator("[data-server-issue-code]")).toHaveCount(0);

  await row.locator("[data-server-revoke]").click();
  const confirm = list.locator("[data-server-revoke-confirm]");
  await expect(confirm).toContainText("「B 端末」を失効させます");
  expect((await calls(page)).map(([c]) => c)).not.toContain(
    "server_terminal_revoke",
  );
  await confirm.locator("[data-server-revoke-yes]").click();
  await expect(row.locator("[data-server-terminal-state]")).toContainText(
    "失効（",
  );
  await expect(row.locator("[data-server-revoke]")).toHaveCount(0);
  expect(await calls(page)).toContainEqual([
    "server_terminal_revoke",
    { id: "t-b" },
  ]);
  // The log kept it (#527 owner, shown since 段階 3 A3).
  await expect(list.locator("[data-server-revoke-done]")).toHaveText(
    "「B 端末」を失効しました。",
  );
  expect((await calls(page)).map(([c]) => c)).not.toContain(
    "server_enrollment_code_issue",
  );
});

test("the server terminal says whether its server can write and lists the relay record (S9b-5c)", async ({
  page,
}) => {
  await mockHost(page, {
    ...embedded,
    server: { ...(embedded.server as Status), writer: "no_writer" },
  });
  await page.evaluate(() => {
    (window as any).__serverHost.relayRecords = [
      {
        seq: 2,
        id: "r-2",
        requestedAtMs: Date.now(),
        terminal: { id: "t-b", name: "B 端末" },
        correlationId: "w-2",
        user: "山田",
        projectId: "p",
        projectDigest: "sha256:0",
        equipmentId: "e1",
        target: "PUMP1.RUN",
        value: true,
        outcome: "refused",
        reason: "hub_unavailable",
      },
      {
        seq: 1,
        id: "r-1",
        requestedAtMs: Date.now() - 60_000,
        terminal: { name: "server の端末" },
        correlationId: "w-1",
        user: "山田",
        projectId: "p",
        projectDigest: "sha256:0",
        equipmentId: "e1",
        target: "PUMP1.SP",
        value: 1.5,
        onBehalfOf: "山田（server の端末）",
        outcome: "accepted",
        auditId: 7,
        finishedAtMs: Date.now() - 59_000,
      },
    ];
  });
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  await expect(win.locator('[data-server-writer="no_writer"]')).toContainText(
    "server に Hub の書き用キーが無いか",
  );
  const records = win.locator("[data-server-relay-records]");
  await expect(records.locator("[data-server-relay-record]")).toHaveCount(2);
  await expect(
    records.locator(
      '[data-server-relay-record="r-2"] [data-server-relay-outcome]',
    ),
  ).toHaveText("送らずに拒否（hub_unavailable）");
  await expect(
    records.locator(
      '[data-server-relay-record="r-1"] [data-server-relay-outcome]',
    ),
  ).toHaveText("Hub が受理・監査 7");
  expect(await calls(page)).toContainEqual([
    "server_relay_records",
    { limit: 100 },
  ]);
});

test("a shared terminal shows the server's writer and no relay record (S9b-5c)", async ({
  page,
}) => {
  await mockHost(page, {
    mode: "shared",
    state: "connected",
    target: sharedTarget,
    terminalId: "t-b",
    server: { ...(embedded.server as Status), writer: "no_writer" },
  });
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  await expect(win.locator('[data-server-writer="no_writer"]')).toContainText(
    "server に Hub の書き用キーが無いか",
  );
  await expect(win.locator("[data-server-relay-records]")).toHaveCount(0);
  expect((await calls(page)).map(([c]) => c)).not.toContain(
    "server_relay_records",
  );
});

test("an unregistered shared terminal is pointed to the pairing, and the header follows the link without the window open (#486 owner)", async ({
  page,
}) => {
  await mockHost(page, shared("not_registered"));
  const entry = page.locator(".app-header [data-server-entry]");
  await expect(entry).toHaveText("server: 未接続");
  await entry.click();
  const win = page.locator("[data-server-status-window]");
  // A shared terminal has no list of its own.
  await expect(win.locator("[data-server-terminals]")).toHaveCount(0);
  // 段階 3 A5: no enrollment code is asked for; the reason names the pairing.
  await expect(win.locator("[data-server-register]")).toHaveCount(0);
  await expect(win.locator("[data-server-register-code]")).toHaveCount(0);
  await expect(win.locator("[data-server-reason]")).toContainText(
    "「承認で登録する」で申し込み",
  );
  await expect(win.locator("[data-server-reason]")).not.toContainText("符号");
  await page.keyboard.press("Escape");

  // Connected, revoked: the header follows each change while closed.
  await hostChanges(
    page,
    `host.status = { mode: "shared", state: "connected", target: ${JSON.stringify(sharedTarget)}, terminalId: "t-b", server: ${JSON.stringify(embedded.server)} };`,
  );
  await expect(entry).toHaveText("server: 接続中（127.0.0.1:8731）");
  await hostChanges(
    page,
    `host.status = ${JSON.stringify(shared("unknown_terminal"))};`,
  );
  await expect(entry).toHaveText("server: 未接続");
  await entry.click();
  await expect(win.locator("[data-server-reason]")).toContainText("失効");
  await expect(win.locator("[data-server-reason]")).toContainText(
    "「承認で登録する」で申し込み直してください",
  );
  await expect(win.locator("[data-server-register]")).toHaveCount(0);
  expect((await calls(page)).map(([c]) => c)).not.toContain("server_register");
});

const fingerprintOf = (n: number) =>
  Array(32).fill(String(n).padStart(2, "0")).join(":");

test("the server terminal listens on the LAN, shows the fingerprint and regenerates it after confirming (S9b-4b2)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.locator(".app-header [data-server-entry]").click();
  const lan = page.locator("[data-server-status-window] [data-server-lan]");
  await expect(lan.locator("[data-server-lan-state]")).toContainText("無効");
  await expect(lan.locator("[data-server-lan-fingerprint]")).toHaveCount(0);

  // The shape is checked before sending.
  await lan.locator("[data-server-lan-enabled]").check();
  await lan.locator("[data-server-lan-port]").fill("http");
  await lan.locator("[data-server-lan-save]").click();
  await expect(lan.locator("[data-server-lan-save-issue]")).toContainText(
    "ポート",
  );
  expect(await calls(page)).not.toContainEqual(
    expect.arrayContaining(["server_lan_set"]),
  );

  await lan.locator("[data-server-lan-port]").fill("8740");
  await lan.locator("[data-server-lan-save]").click();
  await expect(lan.locator("[data-server-lan-saved]")).toContainText(
    "LAN で待ち受けています",
  );
  expect(await calls(page)).toContainEqual([
    "server_lan_set",
    { setting: { enabled: true, address: "0.0.0.0", port: 8740 } },
  ]);
  // The all-interfaces URL is a listener, not the address to give the other
  // terminals (#497 owner).
  await expect(lan.locator("[data-server-lan-listen]")).toHaveText(
    "https://0.0.0.0:8740",
  );
  await expect(lan.locator("[data-server-lan-connect]")).toHaveCount(0);
  await expect(lan.locator("[data-server-lan-guide]")).toContainText(
    "接続先ではありません",
  );
  await expect(lan.locator("[data-server-lan-guide]")).toContainText(
    "https://<IP アドレス>:8740",
  );
  await expect(lan.locator("[data-server-lan-fingerprint]")).toHaveText(
    fingerprintOf(1),
  );

  // Regenerating asks first.
  await lan.locator("[data-server-lan-regenerate]").click();
  const confirm = lan.locator("[data-server-lan-regenerate-confirm]");
  await expect(confirm).toContainText(
    "今つながっている他の端末はすべて切れ、各端末で承認で登録し直すまで接続しません",
  );
  expect((await calls(page)).map(([c]) => c)).not.toContain(
    "server_lan_certificate_regenerate",
  );
  await confirm.locator("[data-server-lan-regenerate-yes]").click();
  await expect(lan.locator("[data-server-lan-new-fingerprint]")).toHaveText(
    fingerprintOf(2),
  );
  await expect(lan.locator("[data-server-lan-fingerprint]")).toHaveText(
    fingerprintOf(2),
  );
  await expect(confirm).toHaveCount(0);

  // A specific address is also the address to connect to.
  await lan.locator("[data-server-lan-address]").fill("192.168.0.10");
  await lan.locator("[data-server-lan-save]").click();
  await expect(lan.locator("[data-server-lan-connect]")).toHaveText(
    "https://192.168.0.10:8740",
  );

  // Saved but not listening is told apart from not saved.
  await page.evaluate(() => {
    (window as any).__serverHost.lanListenError = true;
  });
  await lan.locator("[data-server-lan-port]").fill("8741");
  await lan.locator("[data-server-lan-save]").click();
  await expect(lan.locator("[data-server-lan-save-issue]")).toContainText(
    "設定は保存しましたが、LAN で待ち受けていません",
  );
  await expect(lan.locator("[data-server-lan-listen-issue]")).toBeVisible();
  await expect(lan.locator("[data-server-lan-state]")).toContainText(
    "待ち受けていない",
  );
  await page.evaluate(() => {
    (window as any).__serverHost.lanSetError = {
      code: "storage_failed",
      message: "disk",
    };
  });
  await lan.locator("[data-server-lan-save]").click();
  await expect(lan.locator("[data-server-lan-save-issue]")).toContainText(
    "LAN の設定は変えていません",
  );

  // In operation it cannot be changed until authentication resumes.
  await hostChanges(
    page,
    `host.status = { ...host.status, server: { ...host.status.server, phase: "operational" } };`,
  );
  await expect(lan.locator("[data-server-lan-operational]")).toContainText(
    "運用のフェーズ",
  );
  await expect(lan.locator("[data-server-lan-save]")).toBeDisabled();
  await expect(lan.locator("[data-server-lan-regenerate]")).toHaveCount(0);
});

test("the server terminal tells how a browser reaches it, saves the CA certificate and makes a new CA after confirming (設計 §6)", async ({
  page,
}) => {
  const url = "https://scada-0a1b2c3d.local:8740/browser";
  const lan = {
    enabled: true,
    address: "0.0.0.0",
    port: 8740,
    url: "https://0.0.0.0:8740",
    certificateFingerprint: fingerprintOf(90),
    advertise: { state: "advertising", interfaces: 1 },
  };
  await mockHost(page, {
    ...embedded,
    lan: {
      ...lan,
      browser: {
        url,
        caFingerprint: fingerprintOf(91),
        caNotAfter: 4102444800,
      },
    },
  });
  await page.locator(".app-header [data-server-entry]").click();
  const entry = page.locator("[data-server-browser-access]");
  await expect(entry.locator("[data-server-browser-url]")).toHaveText(url);
  await expect(entry.locator("[data-server-browser-qr]")).toBeVisible();
  await expect(
    entry.locator("[data-server-browser-ca-fingerprint]"),
  ).toHaveText(fingerprintOf(91));
  await expect(
    entry.locator("[data-server-browser-ca-acceptance]"),
  ).toContainText("信頼ストア");
  await expect(entry.locator("[data-server-browser-name-issue]")).toHaveCount(
    0,
  );

  // A closed dialog says nothing; a saved file says which certificate it is.
  const exported = entry.locator("[data-server-browser-ca-exported]");
  await page.evaluate(() => {
    (window as any).__serverHost.exportCancelled = true;
  });
  await entry.locator("[data-server-browser-ca-export]").click();
  await expect(entry.locator("[data-server-browser-ca-export]")).toBeEnabled();
  await expect(exported).toHaveCount(0);
  await page.evaluate(() => {
    (window as any).__serverHost.exportCancelled = false;
  });
  await entry.locator("[data-server-browser-ca-export]").click();
  await expect(exported).toContainText("scada-0a1b2c3d-ca.cer");
  await expect(exported).toContainText(fingerprintOf(91));

  // Nothing is said to be saved when a new CA was made meanwhile.
  await page.evaluate(() => {
    (window as any).__serverHost.exportAnswer = { status: "changed" };
  });
  await entry.locator("[data-server-browser-ca-export]").click();
  await expect(entry.locator("[data-server-browser-ca-error]")).toContainText(
    "保存していません",
  );
  await expect(exported).toHaveCount(0);

  // A new CA asks first, and the file saved before no longer counts.
  await entry.locator("[data-server-browser-ca-regenerate]").click();
  await expect(entry.locator("[data-server-browser-ca-confirm]")).toContainText(
    "新しい証明書を入れ直すまで接続できません",
  );
  expect((await calls(page)).map(([c]) => c)).not.toContain(
    "server_browser_ca_regenerate",
  );
  await entry.locator("[data-server-browser-ca-regenerate-yes]").click();
  await expect(
    entry.locator("[data-server-browser-ca-fingerprint]"),
  ).toHaveText(fingerprintOf(1));
  await expect(
    entry.locator("[data-server-browser-ca-regenerated]"),
  ).toBeVisible();
  await expect(exported).toHaveCount(0);

  // An unusable CA is told without a URL to open or a certificate to save.
  await page.evaluate((lan) => {
    const host = (window as any).__serverHost;
    host.status = {
      ...host.status,
      lan: {
        ...lan,
        browser: { error: { code: "profile_corrupt", message: "format" } },
      },
    };
    host.emit();
  }, lan);
  await expect(entry.locator("[data-server-browser-ca-issue]")).toContainText(
    "ほかの端末の接続には影響しません",
  );
  // Certificates installed before stay on their computers.
  await expect(
    entry.locator("[data-server-browser-ca-acceptance]"),
  ).toBeVisible();
  await expect(entry.locator("[data-server-browser-url]")).toHaveCount(0);
  await expect(entry.locator("[data-server-browser-qr]")).toHaveCount(0);
  await expect(entry.locator("[data-server-browser-ca-export]")).toHaveCount(0);
  await expect(
    entry.locator("[data-server-browser-ca-regenerate]"),
  ).toBeVisible();

  // In operation there is no button, and the section says why.
  await expect(
    entry.locator("[data-server-browser-ca-operational]"),
  ).toHaveCount(0);
  await page.evaluate(() => {
    const host = (window as any).__serverHost;
    host.status = {
      ...host.status,
      server: { ...host.status.server, phase: "operational" },
    };
    host.emit();
  });
  await expect(
    entry.locator("[data-server-browser-ca-operational]"),
  ).toContainText("運用のフェーズでは認証局を作り直せません");
  await expect(
    entry.locator("[data-server-browser-ca-regenerate]"),
  ).toHaveCount(0);

  // The LAN off: no page to open, but the warning stays with the CA.
  await page.evaluate((caFingerprint) => {
    const host = (window as any).__serverHost;
    host.status = {
      ...host.status,
      lan: {
        enabled: false,
        address: "0.0.0.0",
        port: 8740,
        browser: { caFingerprint, caNotAfter: 4102444800 },
      },
    };
    host.emit();
  }, fingerprintOf(91));
  await expect(entry).toContainText("LAN の待ち受けを始めると");
  await expect(
    entry.locator("[data-server-browser-ca-acceptance]"),
  ).toBeVisible();
  await expect(entry.locator("[data-server-browser-qr]")).toHaveCount(0);
});

test("an unreadable certificate can be regenerated from the screen after confirming (#498)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await hostChanges(
    page,
    `host.status = { ...host.status, lan: { enabled: true, address: "0.0.0.0", port: 8740, listenError: { code: "profile_corrupt", message: "lan-certificate.json" } } };`,
  );
  await page.locator(".app-header [data-server-entry]").click();
  const lan = page.locator("[data-server-status-window] [data-server-lan]");
  await expect(lan.locator("[data-server-lan-fingerprint]")).toHaveCount(0);
  await expect(lan.locator("[data-server-lan-listen-issue]")).toContainText(
    "証明書のファイルを読めません",
  );
  await expect(lan.locator("[data-server-lan-listen-issue]")).toContainText(
    "承認で登録し直すまで接続しません",
  );
  await lan.locator("[data-server-lan-regenerate]").click();
  await lan.locator("[data-server-lan-regenerate-yes]").click();
  await expect(lan.locator("[data-server-lan-new-fingerprint]")).toBeVisible();
  await expect(lan.locator("[data-server-lan-fingerprint]")).toBeVisible();
  await expect(lan.locator("[data-server-lan-listen-issue]")).toHaveCount(0);
  await expect(lan.locator("[data-server-lan-state]")).toContainText(
    "待ち受け中",
  );
});

test("a shared terminal refused for a wrong certificate says so everywhere (S9b-4b2)", async ({
  page,
}) => {
  await mockHost(page, shared("not_registered"));
  const entry = page.locator(".app-header [data-server-entry]");
  const win = page.locator("[data-server-status-window]");

  await hostChanges(
    page,
    `host.status = ${JSON.stringify(shared("certificate_mismatch"))};`,
  );
  await expect(entry).toHaveText("server: 証明書が違う");
  await expect(entry).toHaveAttribute("title", /接続先の証明書が違います/);
  await entry.click();
  await expect(win.locator("[data-server-reason]")).toHaveText(
    "接続先の証明書が違います（何も送っていません）。server の証明書が替わったときは、Editor の「server」の窓の「承認で登録する」で登録をやり直してください。",
  );
  // A shared terminal has no LAN listener of its own.
  await expect(win.locator("[data-server-lan]")).toHaveCount(0);
});

test("the server terminal tells whether the LAN listener is advertised over mDNS (段階 2 D1)", async ({
  page,
}) => {
  await mockHost(page, {
    ...embedded,
    lan: {
      enabled: false,
      address: "0.0.0.0",
      port: 8740,
      advertise: { state: "not_listening" },
    },
  });
  await page.locator(".app-header [data-server-entry]").click();
  const lan = page.locator("[data-server-status-window] [data-server-lan]");
  const advertise = lan.locator("[data-server-lan-advertise]");
  await expect(advertise).toHaveText(
    "広告していません（LAN の待ち受けが無効）",
  );

  const listening = `{ enabled: true, address: "0.0.0.0", port: 8740, url: "https://0.0.0.0:8740", certificateFingerprint: "${fingerprintOf(1)}"`;
  // 登録しただけでは「広告中」としない（#523 オーナー）。
  await hostChanges(
    page,
    `host.status = { ...host.status, lan: ${listening}, advertise: { state: "announcing", interfaces: 1 } } };`,
  );
  await expect(advertise).toHaveText(
    "広告を始めています（送信を確かめています。選んだ口: 1）",
  );
  await hostChanges(
    page,
    `host.status = { ...host.status, lan: ${listening}, advertise: { state: "advertising", interfaces: 1 } } };`,
  );
  await expect(advertise).toHaveText(
    "広告中（この PC から少なくとも 1 つの口で送信を確認。選んだ口: 1。プライベート・ドメインの網だけ。別の PC から見えるかは確かめていません）",
  );
  await hostChanges(
    page,
    `host.status = { ...host.status, lan: ${listening}, advertise: { state: "unconfirmed", interfaces: 1, message: "registering again" } } };`,
  );
  await expect(advertise).toContainText("広告を送れていません");
  await expect(lan.locator("[data-server-lan-advertise-detail]")).toHaveText(
    "registering again",
  );
  await hostChanges(
    page,
    `host.status = { ...host.status, lan: ${listening}, advertise: { state: "public_only" } } };`,
  );
  await expect(advertise).toContainText("パブリックだけです");
  await expect(advertise).toContainText("別の端末からは見つかりません");
  await hostChanges(
    page,
    `host.status = { ...host.status, lan: ${listening}, advertise: { state: "unknown_network" } } };`,
  );
  await expect(advertise).toContainText("網の種類が分かりません");
  await expect(lan.locator("[data-server-lan-advertise-detail]")).toHaveCount(
    0,
  );
});

test("the server terminal shows the firewall rules, their commands and whether they are there (段階 2 D3)", async ({
  page,
}) => {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await mockHost(page, embedded);
  await hostChanges(
    page,
    `host.firewallStatus = [
      { kind: "lanTcp", name: "dev.tyaro.banto-scada.lan.tcp.program", state: "missing" },
      { kind: "mdns", name: "dev.tyaro.banto-scada.lan.udp.mdns", state: "conflict", mismatches: ["program", "profile"] },
    ];`,
  );
  await page.locator(".app-header [data-server-entry]").click();
  const lan = page.locator("[data-server-status-window] [data-server-lan]");
  // LAN disabled, and the guide is still there; read only once opened.
  await expect(lan.locator("[data-server-lan-state]")).toContainText("無効");
  const firewall = lan.locator("[data-server-firewall]");
  await expect(firewall).toBeVisible();
  const firewallCalls = async () =>
    (await calls(page)).filter(([c]) => c.startsWith("server_firewall_"));
  expect(await firewallCalls()).toEqual([]);
  await firewall.locator("summary").click();

  const panel = firewall.locator('[data-firewall-panel="server"]');
  await expect(panel.locator("[data-firewall-rule]")).toHaveCount(2);
  const tcp = panel.locator('[data-firewall-rule="lanTcp"]');
  await expect(tcp.locator("[data-firewall-rule-port]")).toHaveText(
    "指定しない（この実行ファイルが待ち受ける全てのポート）",
  );
  await expect(tcp.locator("[data-firewall-rule-warning]").first()).toHaveText(
    "この実行ファイルが待ち受ける全ての TCP ポートを、プライベート・ドメインの網から許可します。",
  );
  await expect(tcp.locator("[data-firewall-rule-state]")).toHaveText(
    "規則がありません。",
  );
  await expect(tcp.locator("[data-firewall-add-command]")).toHaveText(TCP_ADD);
  const mdns = panel.locator('[data-firewall-rule="mdns"]');
  await expect(mdns.locator("[data-firewall-rule-state]")).toHaveText(
    "同じ名前の違う規則があります（違う項目: プログラム・網の種類）。このアプリの規則とみなしません。管理者が中身を確かめてください。",
  );

  // 無い・競合のときは削除の命令をコピーさせず、理由を出す（#525 オーナー）。
  await expect(tcp.locator("[data-firewall-copy-remove]")).toBeDisabled();
  await expect(tcp.locator("[data-firewall-remove-blocked]")).toHaveText(
    "規則がないので、削除は要りません。",
  );
  await expect(tcp.locator("[data-firewall-remove-command]")).toHaveCount(0);
  await expect(mdns.locator("[data-firewall-copy-remove]")).toBeDisabled();
  await expect(mdns.locator("[data-firewall-remove-blocked]")).toContainText(
    "「競合の解消」",
  );
  await expect(mdns.locator("[data-firewall-remove-command]")).toHaveCount(0);

  // Read again: the rule is there now (never told as "reachable").
  await hostChanges(
    page,
    `host.firewallStatus = [
      { kind: "lanTcp", name: "dev.tyaro.banto-scada.lan.tcp.program", state: "present" },
      { kind: "mdns", name: "dev.tyaro.banto-scada.lan.udp.mdns", state: "unknown", reason: "timeout" },
    ];`,
  );
  await panel.locator("[data-firewall-reread]").click();
  await expect(tcp.locator("[data-firewall-rule-state]")).toHaveText(
    "規則があります（この PC の防火壁の規則を読んだだけです。別の PC から届くかは別に確かめてください）。",
  );
  await expect(mdns.locator("[data-firewall-rule-state]")).toHaveText(
    "確かめられません（時間内に読めません）。",
  );
  // 規則があるときだけ削除の命令をコピーできる。確かめられないときはできない。
  await expect(mdns.locator("[data-firewall-copy-remove]")).toBeDisabled();
  await expect(mdns.locator("[data-firewall-remove-blocked]")).toContainText(
    "確かめられないため",
  );
  await tcp.locator("[data-firewall-copy-remove]").click();
  await expect(tcp.locator("[data-firewall-copied]")).toHaveText(
    "コピーしました",
  );
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
    TCP_REMOVE,
  );
  expect((await firewallCalls()).map(([c]) => c)).toEqual([
    "server_firewall_info",
    "server_firewall_status",
    "server_firewall_status",
  ]);
});

/** A pairing as `server_pairings` answers it (段階 3 A3). */
const pairingRow = (id: string, over: Record<string, unknown> = {}) =>
  JSON.stringify({
    pairingId: id,
    terminalName: "B 端末",
    peer: "192.0.2.10",
    number: "012345",
    state: "awaiting_approval",
    terminalConfirmed: false,
    secondsLeft: 120,
    nameRegistered: false,
    ...over,
  });

test("the server terminal shows the pairings and approves or refuses after comparing the number (段階 3 A3)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  const entry = page.locator(".app-header [data-server-entry]");
  await expect(entry).toBeVisible();
  await expect(entry.locator("[data-server-pairings-waiting]")).toHaveCount(0);

  // A terminal asks: the header counts it without the window open.
  await hostChanges(page, `host.pairings.push(${pairingRow("p1")});`);
  await expect(entry.locator("[data-server-pairings-waiting]")).toHaveText(
    "承認待ち 1 件",
  );

  await entry.click();
  const win = page.locator("[data-server-status-window]");
  const row = win.locator('[data-server-pairing="p1"]');
  await expect(row.locator("[data-pairing-name]")).toHaveText("B 端末");
  await expect(row.locator("[data-pairing-peer]")).toHaveText("192.0.2.10");
  await expect(row.locator("[data-pairing-left]")).toContainText("残り 1:");
  await expect(row.locator("[data-pairing-state]")).toHaveText(
    "承認待ち（端末の一致の確認待ち）",
  );

  await row.locator("[data-pairing-open]").click();
  const dialog = page.locator("[data-pairing-dialog]");
  await expect(dialog.locator("[data-pairing-dialog-number]")).toHaveText(
    "012 345",
  );
  await expect(dialog.locator("[data-pairing-question]")).toHaveText(
    "端末の画面の番号と同じですか",
  );
  // Refusal is the default focus: a stray Enter does not approve.
  await expect(dialog.locator("[data-pairing-refuse]")).toBeFocused();
  expect((await calls(page)).map(([c]) => c)).not.toContain(
    "server_pairing_approve",
  );

  await dialog.locator("[data-pairing-approve]").click();
  await expect(dialog).toHaveCount(0);
  expect(await calls(page)).toContainEqual([
    "server_pairing_approve",
    { pairingId: "p1" },
  ]);
  await expect(row.locator("[data-pairing-state]")).toHaveText(
    "承認済み（端末の一致の確認待ち）",
  );
  // Approved is not waiting any more.
  await expect(entry.locator("[data-server-pairings-waiting]")).toHaveCount(0);

  // Another terminal asks; it is refused and leaves the list.
  await hostChanges(
    page,
    `host.pairings.push(${pairingRow("p2", { terminalName: "C 端末", number: "654321" })});`,
  );
  await expect(entry.locator("[data-server-pairings-waiting]")).toHaveText(
    "承認待ち 1 件",
  );
  const other = win.locator('[data-server-pairing="p2"]');
  await other.locator("[data-pairing-open]").click();
  await expect(dialog.locator("[data-pairing-dialog-number]")).toHaveText(
    "654 321",
  );
  await expect(dialog.locator("[data-pairing-refuse]")).toBeFocused();
  await dialog.locator("[data-pairing-refuse]").click();
  await expect(other).toHaveCount(0);
  expect(await calls(page)).toContainEqual([
    "server_pairing_refuse",
    { pairingId: "p2" },
  ]);
  await expect(entry.locator("[data-server-pairings-waiting]")).toHaveCount(0);
  await expect(win.locator('[data-server-pairing="p1"]')).toBeVisible();
});

test("the approval dialog cannot approve once the pairing timed out or was replaced (段階 3 A3)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await expect(page.locator(".app-header [data-server-entry]")).toBeVisible();
  await hostChanges(
    page,
    `host.pairings.push(${pairingRow("p1", { secondsLeft: 3 })});`,
  );
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  await win.locator('[data-server-pairing="p1"] [data-pairing-open]').click();
  const dialog = page.locator("[data-pairing-dialog]");
  const approve = dialog.locator("[data-pairing-approve]");
  await expect(approve).toBeEnabled();
  // The screen's clock runs out: the dialog says so and cannot approve.
  await expect(dialog.locator("[data-pairing-expired]")).toBeVisible({
    timeout: 10_000,
  });
  await expect(approve).toBeDisabled();
  await expect(dialog.locator("[data-pairing-refuse]")).toBeDisabled();
  // The server drops it: still timed out, the number stays for reference.
  await hostChanges(page, `host.pairings = [];`);
  await expect(dialog.locator("[data-pairing-expired]")).toBeVisible();
  await expect(dialog.locator("[data-pairing-dialog-number]")).toHaveText(
    "012 345",
  );
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  // The terminal asked again while the dialog was open: the dialog keeps
  // the pairing it was opened for and never acts on the new one.
  await hostChanges(page, `host.pairings.push(${pairingRow("p2")});`);
  await win.locator('[data-server-pairing="p2"] [data-pairing-open]').click();
  await expect(approve).toBeEnabled();
  await hostChanges(
    page,
    `host.pairings = [${pairingRow("p3", { number: "777777" })}];`,
  );
  await expect(dialog.locator("[data-pairing-gone]")).toBeVisible();
  await expect(dialog.locator("[data-pairing-dialog-number]")).toHaveText(
    "012 345",
  );
  await expect(approve).toBeDisabled();
  expect((await calls(page)).map(([c]) => c)).not.toContain(
    "server_pairing_approve",
  );
});

test("a pairing waiting for its number cannot be approved, and an unlogged revocation says so (段階 3 A3)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await expect(page.locator(".app-header [data-server-entry]")).toBeVisible();
  await hostChanges(
    page,
    `host.pairings.push(${pairingRow("p1", { state: "awaiting_reveal", number: "" })});
     host.terminals.push({ id: "t-b", name: "B 端末", registeredAtMs: Date.now(), revokedAtMs: null, connections: 0 });
     host.revocation = { logged: false, settlesAtStart: true };`,
  );
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  await win.locator('[data-server-pairing="p1"] [data-pairing-open]').click();
  const dialog = page.locator("[data-pairing-dialog]");
  await expect(dialog.locator("[data-pairing-no-number]")).toBeVisible();
  await expect(dialog.locator("[data-pairing-dialog-number]")).toHaveCount(0);
  await expect(dialog.locator("[data-pairing-approve]")).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  const list = win.locator("[data-server-terminals]");
  await list
    .locator('[data-server-terminal="t-b"] [data-server-revoke]')
    .click();
  await list.locator("[data-server-revoke-yes]").click();
  await expect(list.locator("[data-server-revoke-done]")).toHaveText(
    "「B 端末」を失効しました。監査記録は次の起動で照合します。",
  );
  await hostChanges(
    page,
    `host.terminals.push({ id: "t-c", name: "C 端末", registeredAtMs: Date.now(), revokedAtMs: null, connections: 0 });
     host.revocation = { logged: false, settlesAtStart: false };`,
  );
  await list
    .locator('[data-server-terminal="t-c"] [data-server-revoke]')
    .click();
  await list.locator("[data-server-revoke-yes]").click();
  await expect(list.locator("[data-server-revoke-done]")).toHaveText(
    "「C 端末」を失効しました。監査記録は確認できません。",
  );
});

test("a revocation that failed says the terminal stays valid, and an unknown answer is checked against the list (#530 owner)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await expect(page.locator(".app-header [data-server-entry]")).toBeVisible();
  await hostChanges(
    page,
    `host.terminals.push({ id: "t-b", name: "B 端末", registeredAtMs: Date.now(), revokedAtMs: null, connections: 1 });
     host.revokeError = { code: "storage_failed", message: "cannot write the terminal registry" };`,
  );
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  const list = win.locator("[data-server-terminals]");
  const row = list.locator('[data-server-terminal="t-b"]');

  // terminals.json could not be stored: nothing revoked, said so plainly.
  await row.locator("[data-server-revoke]").click();
  const confirm = list.locator("[data-server-revoke-confirm]");
  await confirm.locator("[data-server-revoke-yes]").click();
  await expect(confirm.locator('[role="alert"]')).toContainText(
    "失効できませんでした。端末は有効のままです",
  );
  await expect(confirm.locator('[role="alert"]')).toContainText(
    "書込み権限・空き容量",
  );
  await expect(list.locator("[data-server-revoke-done]")).toHaveCount(0);
  await expect(row).toHaveAttribute("data-revoked", "false");
  await confirm.getByRole("button", { name: "やめる" }).click();

  // The answer was lost after the server revoked: the list says revoked.
  await hostChanges(
    page,
    `host.revokeError = "IPC connection lost"; host.revokeApplies = true;`,
  );
  const listsBefore = (await calls(page)).filter(
    ([c]) => c === "server_terminals",
  ).length;
  await row.locator("[data-server-revoke]").click();
  await confirm.locator("[data-server-revoke-yes]").click();
  const checked = list.locator("[data-server-revoke-checked]");
  await expect(checked).toContainText("答えを確かめられませんでした");
  await expect(checked).toContainText("失効済みです");
  await expect(row).toHaveAttribute("data-revoked", "true");
  expect(
    (await calls(page)).filter(([c]) => c === "server_terminals").length,
  ).toBeGreaterThan(listsBefore);
  await expect(list.locator("[data-server-revoke-done]")).toHaveCount(0);

  // Lost before the server revoked: the list says still valid.
  await hostChanges(
    page,
    `host.terminals.push({ id: "t-c", name: "C 端末", registeredAtMs: Date.now(), revokedAtMs: null, connections: 0 });
     host.revokeError = { code: "unreachable", message: "x" }; host.revokeApplies = false;`,
  );
  const rowC = list.locator('[data-server-terminal="t-c"]');
  await rowC.locator("[data-server-revoke]").click();
  await confirm.locator("[data-server-revoke-yes]").click();
  await expect(checked).toContainText("「C 端末」");
  await expect(checked).toContainText("まだ有効で、失効は効いていません");
  await expect(rowC).toHaveAttribute("data-revoked", "false");
});

test("「状態を読み直す」 reads the pairings again after a failed read (#530 Codex)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.evaluate(() => {
    const host = (window as any).__serverHost;
    host.pairingsError = { code: "server_stopped", message: "stopped" };
  });
  await page.locator(".app-header [data-server-entry]").click();
  const section = page.locator(
    "[data-server-status-window] [data-server-pairings]",
  );
  await expect(section.getByRole("alert")).toBeVisible();

  // The read recovers, but no server event comes: only the button reads again.
  await page.evaluate(
    (change) => {
      new Function("host", change)((window as any).__serverHost);
    },
    `host.pairingsError = null; host.pairings.push(${pairingRow("p1")});`,
  );
  await page.locator("[data-server-refresh]").click();
  await expect(section.locator('[data-server-pairing="p1"]')).toBeVisible();
  await expect(section.getByRole("alert")).toHaveCount(0);
});

test("an unknown revocation is not told from a list older than the one shown (#530 owner)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await expect(page.locator(".app-header [data-server-entry]")).toBeVisible();
  await hostChanges(
    page,
    `host.terminals.push({ id: "t-b", name: "B 端末", registeredAtMs: Date.now(), revokedAtMs: null, connections: 1 });
     host.revokeError = { code: "unreachable", message: "x" }; host.revokeApplies = false;`,
  );
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  const list = win.locator("[data-server-terminals]");
  const row = list.locator('[data-server-terminal="t-b"]');
  const checked = list.locator("[data-server-revoke-checked]");

  // The check's read is held back with the terminal still valid.
  await page.evaluate(
    () => ((window as any).__serverHost.holdNextTerminals = true),
  );
  await row.locator("[data-server-revoke]").click();
  await list
    .locator("[data-server-revoke-confirm] [data-server-revoke-yes]")
    .click();
  await expect(checked).toContainText("失効が効いたかは分かりません");

  // Meanwhile the server revokes and says so: the newer list is shown.
  await hostChanges(page, `host.terminals[0].revokedAtMs = Date.now();`);
  await expect(row).toHaveAttribute("data-revoked", "true");
  await expect(checked).toContainText("失効済みです");

  // The old answer comes back late: neither the list nor the text follows it.
  await page.evaluate(() => (window as any).__serverHost.releaseTerminals());
  await page.waitForTimeout(200);
  await expect(row).toHaveAttribute("data-revoked", "true");
  await expect(checked).toContainText("失効済みです");
  await expect(checked).not.toContainText("まだ有効");
});

test("an unknown revocation's late answer shows nothing after the window closed (#530 owner)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  const entry = page.locator(".app-header [data-server-entry]");
  await expect(entry).toBeVisible();
  await hostChanges(
    page,
    `host.terminals.push({ id: "t-b", name: "B 端末", registeredAtMs: Date.now(), revokedAtMs: null, connections: 1 });
     host.revokeError = { code: "unreachable", message: "x" }; host.revokeApplies = false;`,
  );
  await entry.click();
  const win = page.locator("[data-server-status-window]");
  const list = win.locator("[data-server-terminals]");
  await page.evaluate(
    () => ((window as any).__serverHost.holdNextTerminals = true),
  );
  await list
    .locator('[data-server-terminal="t-b"] [data-server-revoke]')
    .click();
  await list
    .locator("[data-server-revoke-confirm] [data-server-revoke-yes]")
    .click();
  await expect(list.locator("[data-server-revoke-checked]")).toBeVisible();

  await page.keyboard.press("Escape");
  await expect(win).toHaveCount(0);
  await page.evaluate(() => (window as any).__serverHost.releaseTerminals());
  await entry.click();
  await expect(
    page.locator("[data-server-status-window] [data-server-revoke-checked]"),
  ).toHaveCount(0);
});

for (const [label, setup] of [
  [
    "an unknown answer",
    `host.revokeError = { code: "unreachable", message: "x" }; host.revokeApplies = true;`,
  ],
  [
    "a known failure",
    `host.revokeError = { code: "storage_failed", message: "x" };`,
  ],
  ["a success", ``],
] as const) {
  test(`a revocation's late ${label} shows nothing after the window closed (#530 owner)`, async ({
    page,
  }) => {
    await mockHost(page, embedded);
    const entry = page.locator(".app-header [data-server-entry]");
    await expect(entry).toBeVisible();
    await hostChanges(
      page,
      `host.terminals.push({ id: "t-b", name: "B 端末", registeredAtMs: Date.now(), revokedAtMs: null, connections: 1 }); ${setup}`,
    );
    await entry.click();
    const win = page.locator("[data-server-status-window]");
    const list = win.locator("[data-server-terminals]");
    await page.evaluate(() => ((window as any).__serverHost.holdRevoke = true));
    await list
      .locator('[data-server-terminal="t-b"] [data-server-revoke]')
      .click();
    await list
      .locator("[data-server-revoke-confirm] [data-server-revoke-yes]")
      .click();

    await page.keyboard.press("Escape");
    await expect(win).toHaveCount(0);
    await entry.click();
    await expect(win).toBeVisible();
    await page.evaluate(() => (window as any).__serverHost.releaseRevoke());
    await page.waitForTimeout(200);
    for (const mark of [
      "[data-server-revoke-checked]",
      "[data-server-revoke-done]",
      "[data-server-revoke-confirm]",
    ])
      await expect(list.locator(mark)).toHaveCount(0);
  });
}

test("the server terminal saves the alarm server's connection and the alarm source (#480 P6b-2a)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.locator(".app-header [data-server-entry]").click();
  const section = page.locator(
    "[data-server-status-window] [data-alarm-server]",
  );
  await expect(section.locator("[data-alarm-server-state]")).toHaveText(
    "未設定",
  );
  await expect(section.locator("[data-alarm-server-key-stored]")).toHaveCount(
    0,
  );

  // https needs the fingerprint the alarm server's admin reads out.
  await section
    .locator("[data-alarm-server-url]")
    .fill("https://192.0.2.10:8725");
  await expect(
    section.locator("[data-alarm-server-fingerprint-hint]"),
  ).toContainText("banto-alarm-server tls-fingerprint");
  await section.locator("[data-alarm-server-key]").fill("al_e2e_read_key");
  await section.locator("[data-alarm-server-save]").click();
  await expect(section.locator("[data-alarm-server-save-issue]")).toContainText(
    "指紋",
  );
  expect((await calls(page)).map(([c]) => c)).not.toContain(
    "server_alarm_server_save",
  );

  // Plain http to another computer is refused by the host.
  await section
    .locator("[data-alarm-server-url]")
    .fill("http://192.0.2.10:8725");
  await expect(section.locator("[data-alarm-server-fingerprint]")).toHaveCount(
    0,
  );
  await section.locator("[data-alarm-server-save]").click();
  await expect(section.locator("[data-alarm-server-save-issue]")).toContainText(
    "http://127.0.0.1",
  );

  await section
    .locator("[data-alarm-server-url]")
    .fill("http://127.0.0.1:8725");
  await section.locator("[data-alarm-server-key]").fill("al_e2e_read_key");
  await section.locator("[data-alarm-server-save]").click();
  await expect(section.locator("[data-alarm-server-saved]")).toContainText(
    "保存しました",
  );
  await expect(section.locator("[data-alarm-server-key-stored]")).toHaveText(
    "（保存済み）",
  );
  await expect(section.locator("[data-alarm-server-key]")).toHaveValue("");
  await expect(section.locator("[data-alarm-server-state]")).toHaveText(
    "最初の snapshot 待ち",
  );
  await expect(
    section.locator("[data-alarm-server-connection-id]"),
  ).toContainText("c001");
  const saves = (await calls(page)).filter(
    ([c]) => c === "server_alarm_server_save",
  );
  expect(saves.at(-1)![1]).toEqual({
    url: "http://127.0.0.1:8725",
    certificateFingerprint: null,
    readKey: "al_e2e_read_key",
  });

  // The alarm source is stored on its own, without the key.
  await expect(section.locator("[data-alarm-source-save]")).toBeDisabled();
  await section.locator('[data-alarm-source="alarmServer"]').check();
  await section.locator("[data-alarm-source-save]").click();
  await expect(section.locator("[data-alarm-server-saved]")).toContainText(
    "警報の元を保存しました",
  );
  expect(await calls(page)).toContainEqual([
    "server_alarm_source_set",
    { source: "alarmServer" },
  ]);
  await expect(section.locator("[data-alarm-server-key-stored]")).toHaveCount(
    1,
  );

  await section.locator("[data-alarm-server-remove]").click();
  await section.locator("[data-alarm-server-remove-yes]").click();
  await expect(section.locator("[data-alarm-server-state]")).toHaveText(
    "未設定",
  );
  await expect(section.locator("[data-alarm-server-key-stored]")).toHaveCount(
    0,
  );
  await expect(
    section.locator('[data-alarm-source="alarmServer"]'),
  ).toBeChecked();
});

test("a shared terminal has no alarm server section (#480 P6b-2a)", async ({
  page,
}) => {
  await mockHost(page, shared("unreachable"));
  await page.locator(".app-header [data-server-entry]").click();
  await expect(page.locator("[data-server-status-window]")).toBeVisible();
  await expect(page.locator("[data-alarm-server]")).toHaveCount(0);
});

test("a saved connection never shows the previous one's state or certificate expiry (#480 P6b-2a review)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.evaluate(() => {
    const host = (window as any).__serverHost;
    host.alarmSetting = {
      alarmSource: "provisional",
      server: {
        url: "http://127.0.0.1:8725",
        connectionId: "0190a0b0-0000-7000-8000-00000000c00a",
      },
      keyStored: true,
    };
    host.alarmState = "live";
    host.alarmTls = { notAfterMs: 1, expiresSoon: true, expired: false };
  });
  await page.locator(".app-header [data-server-entry]").click();
  const section = page.locator(
    "[data-server-status-window] [data-alarm-server]",
  );
  await expect(section.locator("[data-alarm-server-state]")).toHaveText(
    "受信中",
  );
  await expect(section.locator("[data-alarm-server-tls]")).toContainText(
    "期限が近づいています",
  );

  // A's answer is held; then B is saved and B's status read fails.
  await page.evaluate(() => {
    (window as any).__serverHost.holdAlarmStatus = true;
  });
  await section.locator("[data-alarm-server-refresh]").click();
  await expect
    .poll(() =>
      page.evaluate(
        () => (window as any).__serverHost.releaseAlarmStatus.length,
      ),
    )
    .toBe(1);
  await page.evaluate(() => {
    const host = (window as any).__serverHost;
    host.holdAlarmStatus = false;
    host.alarmStatusError = { code: "server_stopped", message: "stopped" };
  });
  await section
    .locator("[data-alarm-server-url]")
    .fill("http://127.0.0.1:8726");
  await section.locator("[data-alarm-server-key]").fill("al_e2e_read_key");
  await section.locator("[data-alarm-server-save]").click();
  await expect(
    section.locator("[data-alarm-server-connection-id]"),
  ).toContainText("c001");
  await expect(
    section.locator("[data-alarm-server-state-issue]"),
  ).toContainText("server は停止しました");

  // A's late answer arrives: it is dropped.
  await page.evaluate(() => {
    for (const release of (window as any).__serverHost.releaseAlarmStatus)
      release();
  });
  await page.waitForTimeout(100);
  await expect(section.locator("[data-alarm-server-state]")).toHaveCount(0);
  await expect(section.locator("[data-alarm-server-tls]")).toHaveCount(0);
  await expect(
    section.locator("[data-alarm-server-state-issue]"),
  ).toContainText("server は停止しました");
});

test("a key unreadable at startup is read again and re-applied under the same id (#480 P6b-2a review)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.evaluate(() => {
    const host = (window as any).__serverHost;
    host.alarmSetting = {
      alarmSource: "provisional",
      server: {
        url: "http://127.0.0.1:8725",
        connectionId: "0190a0b0-0000-7000-8000-00000000c00b",
      },
      keyStored: true,
    };
    host.alarmState = "alarm_key_unreadable";
    host.alarmReapplyError = { code: "storage_failed", message: "refused" };
  });
  await page.locator(".app-header [data-server-entry]").click();
  const section = page.locator(
    "[data-server-status-window] [data-alarm-server]",
  );
  await expect(section.locator("[data-alarm-server-state]")).toHaveAttribute(
    "data-alarm-server-state",
    "alarm_key_unreadable",
  );
  await expect(
    section.locator("[data-alarm-server-key-unreadable]"),
  ).toContainText("鍵を読み直して当て直す");
  await expect(section.locator("[data-alarm-server-state-issue]")).toHaveCount(
    0,
  );

  // The store is still away: the same state, and the reason why.
  await section.locator("[data-alarm-server-reapply]").click();
  await expect(
    section.locator("[data-alarm-server-reapply-issue]"),
  ).toContainText("まだ読む鍵を資格情報ストアから読めません");
  await expect(section.locator("[data-alarm-server-state]")).toHaveAttribute(
    "data-alarm-server-state",
    "alarm_key_unreadable",
  );

  // The store is back: the mirror runs the same id.
  await page.evaluate(() => {
    (window as any).__serverHost.alarmReapplyError = null;
  });
  await section.locator("[data-alarm-server-reapply]").click();
  await expect(section.locator("[data-alarm-server-state]")).toHaveText(
    "受信中",
  );
  await expect(section.locator("[data-alarm-server-reapply]")).toHaveCount(0);
  await expect(
    section.locator("[data-alarm-server-key-unreadable]"),
  ).toHaveCount(0);
  await expect(
    section.locator("[data-alarm-server-reapply-issue]"),
  ).toHaveCount(0);
  await expect(
    section.locator("[data-alarm-server-connection-id]"),
  ).toContainText("c00b");
  const calls = await page.evaluate(() =>
    (window as any).__serverHost.calls.filter(
      ([c]: [string]) =>
        c === "server_alarm_server_reapply" || c === "server_alarm_server_save",
    ),
  );
  expect(calls).toEqual([
    ["server_alarm_server_reapply", null],
    ["server_alarm_server_reapply", null],
  ]);
});

/** #480 P6b-5b: the provisional Engine's gate the mock host starts with (call before `mockHost`). */
async function withGate(page: Page, gate: Record<string, unknown>) {
  await page.addInitScript((gate) => {
    (window as any).__initialGate = gate;
  }, gate);
}

const ALARM_CONNECTION = {
  alarmSource: "provisional",
  server: {
    url: "http://127.0.0.1:8725",
    connectionId: "0190a0b0-0000-7000-8000-00000000c00a",
  },
  keyStored: true,
};

test("an unconfirmed gate says 切替保留 in the header and the alarm source, and 確かめ直す flips it (#480 P6b-5b)", async ({
  page,
}) => {
  await withGate(page, {
    gate: "pendingUnverified",
    switchPending: false,
    reason: "unknown_hub",
  });
  await mockHost(page, embedded);
  const header = page.locator(".app-header");
  await expect(header).toContainText("警報: 切替保留・判定状態未確認");
  await expect(header).not.toContainText("判定停止");
  await page.evaluate((setting) => {
    const host = (window as any).__serverHost;
    host.alarmSetting = setting;
    host.alarmState = "live";
    host.recheckAnswer = {
      gate: "running",
      switchPending: false,
      reason: null,
    };
  }, ALARM_CONNECTION);
  await page.locator(".app-header [data-server-entry]").click();
  const section = page.locator(
    "[data-server-status-window] [data-alarm-server]",
  );
  const notice = section.locator("[data-provisional-gate]");
  await expect(notice.locator("[data-provisional-gate-heading]")).toHaveText(
    "切替保留・判定状態未確認",
  );
  await expect(notice.locator("[data-provisional-gate-detail]")).toHaveText(
    "警報サーバーがこの Hub を知りません",
  );
  // Nothing pending to revert while the source is provisional.
  await expect(section.locator("[data-alarm-source-revert]")).toHaveCount(0);

  await notice.locator("[data-provisional-gate-recheck]").click();
  await expect(notice.locator("[data-provisional-gate-answer]")).toContainText(
    "暫定 Engine で判定しています",
  );
  await expect(notice.locator("[data-provisional-gate-heading]")).toHaveCount(
    0,
  );
  await expect(header).not.toContainText("警報: 切替保留");
  expect(
    (await calls(page)).filter(([c]) => c === "server_alarm_gate_recheck"),
  ).toHaveLength(1);
});

test("an alarm server already judging is shown with the way to switch the alarm source (#480 P6b-5b)", async ({
  page,
}) => {
  await withGate(page, {
    gate: "alarmServerJudging",
    switchPending: false,
    reason: null,
  });
  await mockHost(page, embedded);
  await expect(page.locator(".app-header")).toContainText(
    "警報: 警報サーバーが判定しています",
  );
  await page.evaluate((setting) => {
    (window as any).__serverHost.alarmSetting = setting;
  }, ALARM_CONNECTION);
  await page.locator(".app-header [data-server-entry]").click();
  const notice = page.locator(
    "[data-server-status-window] [data-alarm-server] [data-provisional-gate]",
  );
  await expect(notice).toHaveAttribute("data-provisional-gate", "judging");
  await expect(notice.locator("[data-provisional-gate-detail]")).toContainText(
    "「警報の元」を「警報サーバー」に切り替えてください",
  );
});

test("a switch refused for unacked alarms says how many and keeps provisional (#480 P6b-5b)", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.evaluate((setting) => {
    const host = (window as any).__serverHost;
    host.alarmSetting = setting;
    host.switchRefusal = {
      code: "provisional_unacked_remain",
      message: "x",
      unackedCount: 3,
    };
  }, ALARM_CONNECTION);
  await page.locator(".app-header [data-server-entry]").click();
  const section = page.locator(
    "[data-server-status-window] [data-alarm-server]",
  );
  await section.locator('[data-alarm-source="alarmServer"]').check();
  await section.locator("[data-alarm-source-save]").click();
  await expect(section.locator("[data-alarm-server-save-issue]")).toHaveText(
    "暫定 Engine に未確認の警報が 3 件残っているため切り替えられません。確認してから、もう一度切り替えてください。",
  );
  await expect(
    section.locator('[data-alarm-source="provisional"]'),
  ).toBeChecked();
});

test("a pending switch offers 暫定に戻す, which stays pending until not applied is confirmed (#480 P6b-5b)", async ({
  page,
}) => {
  await withGate(page, {
    gate: "alarmServer",
    switchPending: true,
    reason: null,
  });
  await mockHost(page, embedded);
  await page.evaluate((setting) => {
    const host = (window as any).__serverHost;
    host.alarmSetting = { ...setting, alarmSource: "alarmServer" };
    host.revertError = { code: "provisional_revert_unconfirmed", message: "x" };
  }, ALARM_CONNECTION);
  await expect(page.locator(".app-header")).toContainText(
    "警報: 切替保留・判定状態未確認",
  );
  await page.locator(".app-header [data-server-entry]").click();
  const section = page.locator(
    "[data-server-status-window] [data-alarm-server]",
  );
  await expect(section.locator("[data-provisional-gate-heading]")).toHaveText(
    "切替保留・判定状態未確認",
  );
  const revert = section.locator("[data-alarm-source-revert]");
  await revert.click();
  await expect(section.locator("[data-alarm-server-save-issue]")).toContainText(
    "未適用だと確かめられなかったため、暫定に戻していません",
  );
  await expect(
    section.locator('[data-alarm-source="alarmServer"]'),
  ).toBeChecked();
  await expect(revert).toBeVisible();

  await page.evaluate(() => {
    (window as any).__serverHost.revertError = null;
  });
  await revert.click();
  await expect(section.locator("[data-alarm-server-saved]")).toContainText(
    "暫定の警報 Engine に戻しました",
  );
  await expect(
    section.locator('[data-alarm-source="provisional"]'),
  ).toBeChecked();
  await expect(revert).toHaveCount(0);
  await expect(section.locator("[data-provisional-gate]")).toHaveCount(0);
});

/** Starts in operation with `role` logged in (`nobody`: no login). */
async function withRole(page: Page, role: string) {
  await page.addInitScript((role) => {
    (window as any).__role = role;
  }, role);
}

const LISTENING = {
  ...embedded,
  lan: {
    enabled: true,
    address: "0.0.0.0",
    port: 8740,
    url: "https://0.0.0.0:8740",
    certificateFingerprint: Array(32).fill("AB").join(":"),
    browser: {
      url: "https://scada-0a1b2c3d.local:8740/browser",
      caFingerprint: Array(32).fill("CD").join(":"),
      caNotAfter: 4102444800,
    },
  },
};

for (const role of ["nobody", "viewer", "editor"]) {
  test(`in operation ${role} reads the server's settings and changes none (server-settings-permission §3)`, async ({
    page,
  }) => {
    await withRole(page, role);
    await mockHost(page, LISTENING);
    await hostChanges(
      page,
      `host.terminals = [{ id: "t1", name: "A 端末", registeredAtMs: 1, connections: 1 }];
       host.pairings.push(${pairingRow("p1")});`,
    );
    await page.locator(".app-header [data-server-entry]").click();
    const win = page.locator("[data-server-status-window]");
    await expect(win).toContainText("認証の運用への移行とは別です");

    const lan = win.locator("[data-server-lan]");
    await expect(lan.locator("[data-server-settings-admin]")).toContainText(
      "管理者だけ",
    );
    await expect(lan.locator("[data-server-lan-enabled]")).toBeDisabled();
    await expect(lan.locator("[data-server-lan-save]")).toBeDisabled();
    await expect(lan.locator("[data-server-lan-regenerate]")).toHaveCount(0);
    // The certificate (no key) is still saved by anyone.
    await expect(win.locator("[data-server-browser-ca-export]")).toBeEnabled();
    await expect(
      win.locator("[data-server-browser-ca-regenerate]"),
    ).toHaveCount(0);
    const alarm = win.locator("[data-alarm-server]");
    await expect(alarm.locator("[data-server-settings-admin]")).toBeVisible();
    await expect(alarm.locator("[data-alarm-server-url]")).toBeDisabled();
    await expect(alarm.locator("[data-alarm-server-save]")).toBeDisabled();
    await expect(alarm.locator("[data-alarm-source-save]")).toBeDisabled();
    await win.getByText("ブラウザ運転のログイン設定").click();
    await expect(win.locator("[data-server-browser-mode-admin]")).toContainText(
      "管理者",
    );
    await expect(win.locator("[data-server-revoke-admin]")).toBeVisible();
    await expect(win.locator("[data-server-revoke]")).toBeDisabled();

    // A pairing is not approved, and refused by anyone.
    await win.locator('[data-server-pairing="p1"] [data-pairing-open]').click();
    const dialog = page.locator("[data-pairing-dialog]");
    await expect(dialog.locator("[data-pairing-admin]")).toBeVisible();
    await expect(dialog.locator("[data-pairing-approve]")).toBeDisabled();
    await dialog.locator("[data-pairing-refuse]").click();
    await expect(dialog).toHaveCount(0);
    expect(
      (await calls(page))
        .filter(
          ([name, args]) =>
            /_(set|save|remove|regenerate|approve|refuse|revoke)$/.test(name) ||
            args?.setting,
        )
        .map(([name]) => name),
    ).toEqual(["server_pairing_refuse"]);
  });
}

test("an Admin in operation changes the server's settings, and a login that ended meanwhile says so", async ({
  page,
}) => {
  await withRole(page, "admin");
  await mockHost(page, LISTENING);
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  const lan = win.locator("[data-server-lan]");
  await expect(win.locator("[data-server-settings-admin]")).toHaveCount(0);
  await lan.locator("[data-server-lan-save]").click();
  await expect(lan.locator("[data-server-lan-saved]")).toBeVisible();

  // The setting shown stays the saved one when the login is refused.
  await win.getByText("ブラウザ運転のログイン設定").click();
  await win.getByLabel("ログインなしで全運転操作を許可する").check();
  await page.evaluate(() => {
    (window as any).__serverHost.browserModeError = "auth_changed";
  });
  await win.getByRole("button", { name: "ログイン設定を保存" }).click();
  await expect(win.locator("[data-server-browser-mode-refused]")).toContainText(
    "途中で",
  );
  await expect(
    win.getByText(/保存済みの設定は「個人ログイン必須」/),
  ).toBeVisible();

  // The host refuses; the window reads the login again and follows it.
  await page.evaluate(() => {
    const host = (window as any).__serverHost;
    host.role = "nobody";
    host.lanSetError = "unauthorized";
  });
  await lan.locator("[data-server-lan-save]").click();
  await expect(lan.locator("[data-server-lan-save-issue]")).toContainText(
    "管理者のログインが必要です。変更していません",
  );
  await expect(lan.locator("[data-server-lan-save]")).toBeDisabled();
  await expect(lan.locator("[data-server-settings-admin]")).toBeVisible();
});
