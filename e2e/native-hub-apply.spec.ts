import { expect, test, type Page } from "@playwright/test";
import { chooseTheme } from "./helpers/designer";

// PR-E2: Editor applies the saved Hub record to operation (the server) only
// on request, after a confirmation whose default is Cancel.

const A = "http://hub-a:8722";
const B = "http://hub-b:8722";

interface Mock {
  applied: string | null;
  saved: string | null;
  key: string | null;
  refuse?: string;
  /** The saved record differs in its read key only (the endpoint is the same). */
  keyDiffers?: boolean;
  /** hub_connect waits until `__releaseConnect()` is called. */
  holdConnect?: boolean;
  /** The saved record changes just before the apply reaches the server. */
  changeBeforeApply?: boolean;
  /** In operation: who is signed in. Absent: initial setup, login-free. */
  role?: "admin" | "editor" | "viewer" | "none";
  /** The check before a change is refused so; the read must go on. */
  refuseCheck?: string;
  /** hub_change_check waits until `__releaseCheck()` is called. */
  holdCheck?: boolean;
  /** Who is signed in, for `hub_change_check`'s permit. */
  person?: string;
  /** An explicit hub_connect is refused so (the session ended meanwhile). */
  refuseConnect?: string;
}

async function open(page: Page, mock: Mock) {
  await page.addInitScript((initial: Mock) => {
    const state = { ...initial, version: 0 };
    const calls: string[] = [];
    const args: unknown[] = [];
    const connects: unknown[] = [];
    let release: () => void = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    let releaseCheck: () => void = () => {};
    const checked = new Promise<void>((resolve) => (releaseCheck = resolve));
    Object.assign(window, {
      __hubApplyCalls: calls,
      __hubApplyArgs: args,
      __hubConnectArgs: connects,
      __releaseConnect: () => release(),
      __releaseCheck: () => releaseCheck(),
      /** Another Admin takes the session. */
      __handOver: (person: string) => (state.person = person),
      /** Saves another record, as a Hub tried elsewhere would. */
      __saveOther: (endpoint: string) => {
        state.saved = endpoint;
        state.version++;
      },
    });
    const session = () =>
      state.role === "none"
        ? null
        : { id: "user", name: "利用者", role: state.role ?? "admin" };
    const view = () => ({
      appliedEndpoint: state.applied,
      savedEndpoint: state.saved,
      writeKeyEndpoint: state.key,
      savedMatchesApplied: state.applied === state.saved && !state.keyDiffers,
      savedToken: state.saved ? `stamp-${state.saved}-${state.version}` : null,
    });
    Object.defineProperty(window, "__TAURI_INTERNALS__", {
      value: {
        invoke: async (
          command: string,
          payload?: {
            savedToken?: string;
            explicitReconnect?: boolean;
            endpoint?: string;
            changePermit?: string;
          },
        ) => {
          calls.push(command);
          if (command === "auth_phase")
            return {
              phase: state.role ? "operational" : "initializing",
              authDisabled: !state.role,
              hasAdmin: false,
            };
          if (command === "auth_resolve")
            return {
              identity: session(),
              kind: state.role ? "account" : "local",
              checked: 1,
              current: 1,
              stale: false,
            };
          if (command === "hub_saved_endpoint") return state.saved;
          if (command === "hub_change_check") {
            const asked = `permit-${state.person}-${payload?.endpoint}`;
            if (state.holdCheck) await checked;
            if (state.refuseCheck) throw state.refuseCheck;
            return asked;
          }
          if (command === "hub_connect") {
            if (state.holdConnect) await held;
            connects.push(payload);
            if (
              payload?.explicitReconnect &&
              payload.changePermit !==
                `permit-${state.person}-${payload.endpoint}`
            )
              throw "auth_changed";
            if (payload?.explicitReconnect && state.refuseConnect) {
              state.role = "none";
              throw state.refuseConnect;
            }
            return { state: "offline", cause: "test" };
          }
          if (command === "hub_disconnect") return null;
          if (command === "server_hub_applied") return view();
          if (command === "server_hub_apply") {
            args.push(payload);
            if (state.changeBeforeApply) state.version++;
            if (payload?.savedToken !== view().savedToken)
              throw "saved_hub_changed";
            if (state.refuse) throw state.refuse;
            state.applied = state.saved;
            state.keyDiffers = false;
            return view();
          }
          throw new Error(`Unexpected command: ${command}`);
        },
      },
    });
  }, mock);
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.goto("/");
  await page.locator(".app-header .hub-connection summary").click();
  await expect(page.getByLabel("Hub 接続先")).toBeVisible();
}

const applyCalls = (page: Page) =>
  page.evaluate(
    () =>
      (
        window as unknown as { __hubApplyCalls: string[] }
      ).__hubApplyCalls.filter((command) => command === "server_hub_apply")
        .length,
  );

const applyButton = (page: Page) =>
  page
    .locator("[data-hub-apply]")
    .getByRole("button", { name: "運用に適用", exact: true });

test("no apply button while the saved Hub is the applied one", async ({
  page,
}) => {
  await open(page, { applied: A, saved: A, key: A });
  await expect(page.locator("[data-hub-apply-same]")).toContainText(
    `運用に適用済み: ${A}`,
  );
  await expect(applyButton(page)).toHaveCount(0);
});

test("a read key issued again for the same endpoint can be applied", async ({
  page,
}) => {
  await open(page, { applied: A, saved: A, key: A, keyDiffers: true });
  await expect(page.locator("[data-hub-apply-same]")).toHaveCount(0);
  await expect(page.locator("[data-hub-apply-diff]")).toContainText(
    "保存済みの記録（読み用キー）が運用に適用済みのものと違います",
  );
  await applyButton(page).click();
  const dialog = page.getByRole("alertdialog", { name: "Hub を運用に適用" });
  await expect(dialog).toContainText(
    "server の読取りと書込みの先は同じ Hub のまま、新しい記録で読み直します",
  );
  await expect(dialog).not.toContainText("の先が");
  await dialog.getByRole("button", { name: "運用に適用", exact: true }).click();
  await expect(page.locator("[data-hub-apply-result]")).toContainText(
    `運用に適用しました: ${A}`,
  );
  await expect(applyButton(page)).toHaveCount(0);
  await expect(page.locator("[data-hub-apply-same]")).toBeVisible();
  expect(await applyCalls(page)).toBe(1);
});

test("the apply is confirmed with Cancel first and called once", async ({
  page,
}) => {
  await open(page, { applied: A, saved: B, key: A });
  await expect(page.locator("[data-hub-apply-diff]")).toContainText(
    `運用（server）は ${A} を使っています`,
  );
  await expect(page.locator("[data-hub-apply-warning]")).toContainText(
    "書き用キーが登録されていません",
  );

  // Cancel: nothing applied.
  await applyButton(page).click();
  const dialog = page.getByRole("alertdialog", { name: "Hub を運用に適用" });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText(
    `server の読取りと書込みの先が ${B} に替わります`,
  );
  await expect(dialog).toContainText(
    "共有の端末の表示と書込みもこの Hub に替わります",
  );
  await expect(dialog).toContainText("確かめ中の書込みの確認は閉じます（R5）");
  await expect(dialog).toContainText("no_writer");
  const cancel = dialog.getByRole("button", { name: "取消", exact: true });
  await expect(cancel).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  expect(await applyCalls(page)).toBe(0);
  await expect(applyButton(page)).toBeVisible();

  // Escape cancels too.
  await applyButton(page).click();
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  expect(await applyCalls(page)).toBe(0);

  // Apply: once, and the result is shown in the popover.
  await applyButton(page).click();
  await dialog.getByRole("button", { name: "運用に適用", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(page.locator("[data-hub-apply-result]")).toContainText(
    `運用に適用しました: ${B}`,
  );
  await expect(page.locator("[data-hub-apply-result]")).toContainText(
    "書込みはできません",
  );
  await expect(applyButton(page)).toHaveCount(0);
  expect(await applyCalls(page)).toBe(1);
});

test("a refused apply shows why", async ({ page }) => {
  await open(page, { applied: A, saved: B, key: B, refuse: "no_saved_hub" });
  await expect(page.locator("[data-hub-apply-warning]")).toHaveCount(0);
  await applyButton(page).click();
  const dialog = page.getByRole("alertdialog", { name: "Hub を運用に適用" });
  await expect(dialog).not.toContainText("no_writer");
  await dialog.getByRole("button", { name: "運用に適用", exact: true }).click();
  await expect(page.locator("[data-hub-apply-result]")).toContainText(
    "保存済みの Hub の接続先が無い",
  );
  expect(await applyCalls(page)).toBe(1);
});

for (const theme of ["light", "dark"])
  test(`the apply confirmation stays readable in ${theme}`, async ({
    page,
  }) => {
    await open(page, { applied: A, saved: B, key: A });
    await page.keyboard.press("Escape");
    await chooseTheme(page, theme);
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    await page.locator(".app-header .hub-connection summary").click();
    await applyButton(page).click();
    const dialog = page.getByRole("alertdialog", { name: "Hub を運用に適用" });
    await expect(dialog).toBeVisible();
    const message = dialog.locator("p").first();
    const [color, background] = await message.evaluate((element) => {
      let node: Element | null = element;
      let background = "rgba(0, 0, 0, 0)";
      while (node && background === "rgba(0, 0, 0, 0)") {
        background = getComputedStyle(node).backgroundColor;
        node = node.parentElement;
      }
      return [getComputedStyle(element).color, background];
    });
    expect(color).not.toBe(background);
    // The dialog is on top of the header and the page (nothing covers it).
    const box = await dialog.boundingBox();
    expect(box).not.toBeNull();
    const onTop = await page.evaluate(
      ({ x, y }) =>
        !!document.elementFromPoint(x, y)?.closest('[role="alertdialog"]'),
      { x: box!.x + box!.width / 2, y: box!.y + 8 },
    );
    expect(onTop).toBe(true);
    await expect(
      dialog.getByRole("button", { name: "取消", exact: true }),
    ).toBeFocused();
  });

test("the saved record's stamp goes with the apply command", async ({
  page,
}) => {
  await open(page, { applied: A, saved: B, key: B });
  await applyButton(page).click();
  const dialog = page.getByRole("alertdialog", { name: "Hub を運用に適用" });
  await dialog.getByRole("button", { name: "運用に適用", exact: true }).click();
  await expect(page.locator("[data-hub-apply-result]")).toContainText(
    `運用に適用しました: ${B}`,
  );
  const args = await page.evaluate(
    () => (window as unknown as { __hubApplyArgs: unknown[] }).__hubApplyArgs,
  );
  expect(args).toEqual([{ savedToken: `stamp-${B}-0` }]);
});

test("a record changed after the confirmation opened is not applied", async ({
  page,
}) => {
  await open(page, { applied: A, saved: B, key: B, changeBeforeApply: true });
  await applyButton(page).click();
  const dialog = page.getByRole("alertdialog", { name: "Hub を運用に適用" });
  await dialog.getByRole("button", { name: "運用に適用", exact: true }).click();
  await expect(page.locator("[data-hub-apply-result]")).toContainText(
    "確認の間に保存済みの Hub の記録が替わりました。適用していません。表示を確かめ直してください",
  );
  // Nothing was applied: the difference is still shown, and can be asked again.
  await expect(page.locator("[data-hub-apply-diff]")).toBeVisible();
  await expect(applyButton(page)).toBeEnabled();
});

test("the apply button is disabled while a connection is tried", async ({
  page,
}) => {
  await open(page, { applied: A, saved: B, key: B, holdConnect: true });
  await expect(page.locator("[data-hub-apply-diff]")).toBeVisible();
  await expect(applyButton(page)).toBeDisabled();
  expect(await applyCalls(page)).toBe(0);
  await page.evaluate(() =>
    (window as unknown as { __releaseConnect: () => void }).__releaseConnect(),
  );
  await expect(applyButton(page)).toBeEnabled();
  // The record was read again after the try, before the button came back.
  await applyButton(page).click();
  await expect(
    page.getByRole("alertdialog", { name: "Hub を運用に適用" }),
  ).toBeVisible();
});

test("a read again while the confirmation is open does not change it", async ({
  page,
}) => {
  const C = "http://hub-c:8722";
  await open(page, { applied: A, saved: B, key: B });
  await applyButton(page).click();
  const dialog = page.getByRole("alertdialog", { name: "Hub を運用に適用" });
  await expect(dialog).toContainText(B);
  // Another record is saved and the window reads the state again.
  await page.evaluate((endpoint) => {
    const w = window as unknown as { __saveOther: (e: string) => void };
    w.__saveOther(endpoint);
    document
      .querySelector(".hub-connection")!
      .dispatchEvent(new Event("toggle"));
  }, C);
  await expect(page.locator("[data-hub-apply-diff]")).toContainText(C);
  await expect(dialog).toContainText(B);
  await expect(dialog).not.toContainText(C);
  await dialog.getByRole("button", { name: "運用に適用", exact: true }).click();
  // The stamp is the one shown with the text; the changed record is refused.
  await expect(page.locator("[data-hub-apply-result]")).toContainText(
    "確認の間に保存済みの Hub の記録が替わりました",
  );
  const args = await page.evaluate(
    () => (window as unknown as { __hubApplyArgs: unknown[] }).__hubApplyArgs,
  );
  expect(args).toEqual([{ savedToken: `stamp-${B}-0` }]);
});

test("in operation only an Admin changes the Hub; others connect with the saved one", async ({
  page,
}) => {
  await open(page, { applied: A, saved: B, key: A, role: "viewer" });
  const endpoint = page.getByLabel("Hub 接続先");
  await expect(endpoint).toHaveValue(B);
  await expect(endpoint).toBeDisabled();
  await expect(applyButton(page)).toBeDisabled();
  await expect(page.locator("#hub-key-access")).toContainText(
    "管理者だけが行えます",
  );
  await page.getByRole("button", { name: "接続", exact: true }).click();
  await expect
    .poll(() =>
      page.evaluate(() =>
        (window as any).__hubConnectArgs.map((a: any) => a.explicitReconnect),
      ),
    )
    .toEqual([false, false]);
});

test("an Admin signed in changes the Hub in operation", async ({ page }) => {
  await open(page, { applied: A, saved: B, key: A, role: "admin" });
  await expect(page.getByLabel("Hub 接続先")).toBeEnabled();
  await expect(applyButton(page)).toBeEnabled();
});

test("a refused change says why and keeps the connection shown", async ({
  page,
}) => {
  await open(page, {
    applied: A,
    saved: B,
    key: A,
    role: "admin",
    refuseConnect: "unauthorized",
  });
  const endpoint = page.getByLabel("Hub 接続先");
  await endpoint.fill("http://hub-c:8722");
  await page.getByRole("button", { name: "接続", exact: true }).click();
  await expect(
    page.getByRole("alert").filter({ hasText: "管理者のログインが必要" }),
  ).toBeVisible();
  await expect(
    page.getByRole("status").filter({ hasText: "Hub接続: offline / test" }),
  ).toBeVisible();
  // The session ended: the field names the saved Hub again.
  await expect(endpoint).toHaveValue(B);
  await expect(endpoint).toBeDisabled();
});

test("a Hub that does not answer leaves the connection and the input", async ({
  page,
}) => {
  await open(page, {
    applied: A,
    saved: B,
    key: A,
    role: "admin",
    refuseCheck: "hub_no_answer",
  });
  const endpoint = page.getByLabel("Hub 接続先");
  await endpoint.fill("http://hub-c:8722");
  await page.getByRole("button", { name: "接続", exact: true }).click();
  await expect(
    page.getByRole("alert").filter({ hasText: "応答がないため" }),
  ).toBeVisible();
  await expect(
    page.getByRole("status").filter({ hasText: "Hub接続: offline / test" }),
  ).toBeVisible();
  await expect(endpoint).toHaveValue("http://hub-c:8722");
  // Only the start of the window connected: the change never began.
  expect(
    await page.evaluate(() =>
      (window as any).__hubConnectArgs.map((a: any) => a.explicitReconnect),
    ),
  ).toEqual([false]);
});

test("a press whose Admin was replaced during the check changes nothing", async ({
  page,
}) => {
  const C = "http://hub-c:8722";
  await open(page, {
    applied: A,
    saved: B,
    key: A,
    role: "admin",
    person: "first",
    holdCheck: true,
  });
  const endpoint = page.getByLabel("Hub 接続先");
  const connect = page.getByRole("button", { name: "接続", exact: true });
  await endpoint.fill(C);
  await connect.click();
  await expect(connect).toBeDisabled();
  await page.evaluate(() => {
    const w = window as any;
    w.__handOver("second");
    w.__releaseCheck();
  });
  await expect(
    page.getByRole("alert").filter({ hasText: "途中でログインの状態" }),
  ).toBeVisible();
  await expect(
    page.getByRole("status").filter({ hasText: "Hub接続: offline / test" }),
  ).toBeVisible();
  // The connection went with the first Admin's permit, and only once.
  const explicit = () =>
    page.evaluate(() =>
      (window as any).__hubConnectArgs
        .filter((a: any) => a.explicitReconnect)
        .map((a: any) => [a.endpoint, a.changePermit]),
    );
  expect(await explicit()).toEqual([[C, `permit-first-${C}`]]);
  // Pressed again, it is the second Admin's own operation.
  await connect.click();
  await expect.poll(explicit).toEqual([
    [C, `permit-first-${C}`],
    [C, `permit-second-${C}`],
  ]);
  await expect(
    page.getByRole("alert").filter({ hasText: "途中でログインの状態" }),
  ).toHaveCount(0);
});
