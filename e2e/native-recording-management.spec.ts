import { expect, test, type Page } from "@playwright/test";
import sample from "../examples/minimal.project.json" with { type: "json" };
import { openProject } from "./helpers/project-files";

// The desktop shell over a mocked Tauri IPC: the recording management
// service comes from `recording_context`, its inspection is
// `recording_status`, and an administrator's first setup, stop,
// reconfiguration and resume are `recording_initial_setup`,
// `recording_stop`, `recording_reconfigure` and `recording_resume`
// (product-owner design §5, §8-5), and the owner rebind reads
// `recording_slot` and calls `recording_owner_rebind` (§7.2). The App, menu,
// Modal and controller are production.
const plan = {
  version: 1,
  kind: "recordingPlan",
  planId: "plan-a",
  revision: 1,
  enabled: true,
  group: {
    groupId: "group",
    hubRef: "hub",
    periodMs: 1000,
    members: [
      {
        memberId: "member-0",
        externalName: "Plant.Number",
        valueType: "number",
      },
    ],
  },
};
const planned = { ...structuredClone(sample), recordingPlan: plan };

type Activation = "active" | "closed" | "interrupted";

/** The host starts with no applied plan, or with one whose latest activation
 * is in the given state; `failures` are the error kinds each command answers
 * first, in order. */
async function mockNativeHost(
  page: Page,
  role: "admin" | "viewer",
  start: {
    activation?: Activation;
    failures?: Record<string, string[]>;
    /** The Project revision of the installed owner's context. */
    slotRevision?: number;
    /** What `recording_retention_preview` answers. */
    retention?: Record<string, unknown>;
  } = {},
) {
  await page.addInitScript(
    ({ role, plan, start, projectId }) => {
      let nextId = 0;
      Object.assign(window, { __recordingProjectId: projectId });
      const host = {
        role,
        applied: start.activation !== undefined,
        activation: (start.activation ?? null) as Activation | null,
        activations: start.activation ? 1 : 0,
        failures: start.failures ?? {
          recording_initial_setup: ["tags_unresolved"],
        },
        setups: [] as string[],
        calls: [] as string[],
        statuses: 0,
        historyContexts: 0,
        slotRevision: start.slotRevision ?? null,
        retention: start.retention ?? {
          kind: "new",
          nowMs: 1000,
          cutoffMs: null,
          fenceMs: null,
          oldestMs: null,
          latestMs: null,
          policyId: null,
          retainForMs: null,
        },
        retentionRequests: [] as unknown[],
        /** Answers the deletion; unset, it answers at once. */
        hold: false,
        /** The resume is accepted, but the recording does not run. */
        starting: false,
        release: undefined as (() => void) | undefined,
        outcome: undefined as Record<string, unknown> | undefined,
      };
      const fail = (command: string) => {
        const kind = host.failures[command]?.shift();
        if (kind) throw { kind };
      };
      const begin = () => {
        host.activation = "active";
        host.activations++;
      };
      Object.assign(window, { __recordingHost: host });
      const context = (project: any) => ({
        version: 1,
        kind: "recordingManagementContext",
        contextId: "host:test",
        projectId: project.manifest.projectId,
        projectRevision: project.manifest.projectRevision,
        deploymentId: "deployment:test",
        storeId: "store:test",
        historianNamespace: "historian:test",
      });
      const running = () => host.activation === "active";
      const database = () =>
        host.applied
          ? {
              state: "available",
              snapshotCommit: 6,
              currentMappingRevision: 1,
              currentRetentionAppliedRevision: 1,
              applied: {
                appliedRevision: 1,
                commitVersion: 4,
                desired: plan,
                mappingRevision: 1,
                retentionAppliedRevision: 1,
              },
              latestActivation: host.activation && {
                activationId: `activation:${host.activations}`,
                appliedRevision: 1,
                commitVersion: 5,
                sessionId: `session:${host.activations}`,
                state: host.activation,
                committedThrough: 0,
                endCommitVersion: host.activation === "active" ? null : 6,
              },
              activeSessionId:
                host.activation === "active"
                  ? `session:${host.activations}`
                  : null,
              activeRetentionJobId: null,
              retentionFence: { cutoffMs: null, commitVersion: 0 },
            }
          : {
              state: "available",
              snapshotCommit: 0,
              currentMappingRevision: null,
              currentRetentionAppliedRevision: null,
              applied: null,
              latestActivation: null,
              activeSessionId: null,
              activeRetentionJobId: null,
              retentionFence: { cutoffMs: null, commitVersion: 0 },
            };
      Object.defineProperty(window, "__TAURI_INTERNALS__", {
        value: {
          transformCallback() {
            return ++nextId;
          },
          async invoke(command: string, args: Record<string, any> = {}) {
            switch (command) {
              case "plugin:event|listen":
                return ++nextId;
              case "plugin:event|unlisten":
              case "hub_saved_endpoint":
                return null;
              case "hub_connect":
                return { state: "offline", cause: "test" };
              case "auth_phase":
                return {
                  phase: "initializing",
                  authDisabled: true,
                  hasAdmin: false,
                };
              case "auth_resolve":
                return {
                  identity: { id: "local", name: "ローカル", role: host.role },
                  kind: "local",
                  checked: 1,
                  current: 1,
                  stale: false,
                };
              case "history_context":
                host.historyContexts++;
                return null;
              case "recording_context":
                return context(JSON.parse(args.projectJson));
              case "recording_status":
                host.statuses++;
                return {
                  version: 1,
                  kind: "recordingInspectionResponse",
                  request: args.request,
                  database: database(),
                  host: {
                    state: "observed",
                    observedAtMs: 1000,
                    runRef: running() ? `run:${host.activations}` : null,
                    sessionId: running() ? `session:${host.activations}` : null,
                    phase: running()
                      ? "running"
                      : host.activation === "closed"
                        ? "joined"
                        : "idle",
                    stopRequested: false,
                    issue: "none",
                    cleanup: "unknown",
                    sourceShutdown: "unknown",
                    planRecoveryRequired: false,
                    retentionRearmRequired: false,
                    retentionJobPending: false,
                  },
                  sdk: { state: "unknown" },
                };
              case "recording_initial_setup":
                host.setups.push(
                  JSON.parse(args.projectJson).recordingPlan.planId,
                );
                fail(command);
                host.applied = true;
                begin();
                return { phase: "running", owner: "installed" };
              case "recording_stop":
                host.calls.push(command);
                fail(command);
                host.activation = "closed";
                return { phase: "joined" };
              case "recording_reconfigure":
                host.calls.push(command);
                fail(command);
                return { applied: "applied", enabled: true };
              case "recording_resume":
                host.calls.push(command);
                fail(command);
                begin();
                return { phase: "running", owner: "installed" };
              case "recording_retention_preview":
                fail(command);
                return { ...host.retention };
              case "recording_retention_run": {
                host.calls.push(command);
                host.retentionRequests.push(args.request);
                if (host.hold)
                  await new Promise<void>((done) => (host.release = done));
                // The host stops and resumes the recording in the same call.
                const part = (name: string, run: () => object) => {
                  try {
                    fail(name);
                    return { ok: true, ...run() };
                  } catch (error) {
                    return { ok: false, error: (error as any).kind };
                  }
                };
                const recording = args.recording;
                const stop =
                  recording &&
                  part("recording_stop", () => {
                    if (recording.sessionId !== `session:${host.activations}`)
                      throw { kind: "recording_changed" };
                    host.activation = "closed";
                    return { phase: "joined" };
                  });
                if (stop && !stop.ok) return { stop, run: null, resume: null };
                const run: any = part(command, () => {
                  if (running()) throw { kind: "not_allowed" };
                  const cutoff =
                    args.request.confirmedCutoffMs ?? args.request.cutoffMs;
                  if (host.outcome) return host.outcome;
                  const { jobId, deletedTicks, ...rest } =
                    host.retention as any;
                  host.retention = {
                    ...rest,
                    kind: "new",
                    fenceMs: cutoff,
                    cutoffMs: rest.nowMs - rest.retainForMs,
                    oldestMs: cutoff,
                  };
                  return {
                    outcome: "completed",
                    reason: null,
                    deletedTicks: 1200,
                    fenceMs: cutoff,
                    jobPending: false,
                    elapsedMs: 10,
                  };
                });
                const resume =
                  recording && !run.jobPending
                    ? part("recording_resume", () => {
                        if (host.starting)
                          return { phase: "starting", owner: "installed" };
                        begin();
                        return { phase: "running", owner: "installed" };
                      })
                    : null;
                return { stop, run, resume };
              }
              case "recording_slot":
                return running() && host.slotRevision !== null
                  ? {
                      state: "installed",
                      generation: 1,
                      scope: {
                        ownerRef: "owner:test",
                        ownerEpoch: "epoch:test",
                        context: {
                          target: {
                            projectId: (window as any).__recordingProjectId,
                            projectRevision: host.slotRevision,
                          },
                        },
                      },
                    }
                  : { state: "empty", reason: "no_recording_run" };
              case "recording_owner_rebind": {
                host.calls.push(command);
                fail(command);
                const project = JSON.parse(args.projectJson);
                host.slotRevision = project.manifest.projectRevision;
                return { owner: "installed" };
              }
            }
            throw new Error(`Unexpected command: ${command}`);
          },
        },
      });
    },
    { role, plan, start, projectId: sample.manifest.projectId },
  );
}

const dialog = (page: Page) =>
  page.getByRole("dialog", { name: "記録管理状態", exact: true });
const host = (page: Page) =>
  page.evaluate(() => {
    const h = (window as any).__recordingHost;
    return {
      setups: [...h.setups],
      calls: [...h.calls],
      statuses: h.statuses,
      historyContexts: h.historyContexts,
    };
  });

async function open(page: Page) {
  await page
    .getByRole("menubar", { name: "Designer メニューバー" })
    .getByRole("menuitem", { name: "記録", exact: true })
    .click();
  await page
    .getByRole("menuitem", { name: "記録管理状態", exact: true })
    .click();
  await expect(dialog(page)).toBeVisible();
}

function file(project: unknown) {
  return {
    name: "recording.project.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  };
}

test("an administrator inspects, retries and completes the first setup", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 1000 });
  await mockNativeHost(page, "admin");
  await page.goto("/");
  await openProject(page, file(planned));
  await open(page);
  const root = dialog(page);
  const setup = root.getByRole("button", { name: "初回設定と開始" });
  // Not before an inspection shows the DB has no applied plan.
  await expect(setup).toBeDisabled();
  await root.getByRole("button", { name: "状態を照会", exact: true }).click();
  await expect(root.locator("[data-comparison]")).toHaveAttribute(
    "data-comparison",
    "notApplied",
  );
  await expect(setup).toBeEnabled();

  await setup.click();
  await expect(root.getByRole("alert")).toContainText(
    "希望設定のタグがHubのカタログにありません",
  );
  // The same command again after the failure.
  await expect(setup).toBeEnabled();
  const before = (await host(page)).historyContexts;
  await setup.click();
  await expect(root.locator('[data-recording-setup-result="ok"]')).toHaveText(
    "記録を開始しました",
  );
  await expect(root.locator("[data-comparison]")).toHaveAttribute(
    "data-comparison",
    "matches",
  );
  await expect(
    root.locator('section[aria-label="Hostの別時点観測"]'),
  ).toContainText("run:1");
  await expect(setup).toBeDisabled();
  const after = await host(page);
  expect(after.setups).toEqual(["plan-a", "plan-a"]);
  // History asks for the new applied plan's context.
  expect(after.historyContexts).toBeGreaterThan(before);
});

test("an administrator stops, applies the plan while stopped and resumes", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 1000 });
  await mockNativeHost(page, "admin", {
    activation: "active",
    failures: { recording_reconfigure: ["plan_conflict"] },
  });
  await page.goto("/");
  await openProject(page, file(planned));
  await open(page);
  const root = dialog(page);
  const stop = root.locator("[data-recording-stop]");
  const reconfigure = root.locator("[data-recording-reconfigure]");
  const resume = root.locator("[data-recording-resume]");
  const result = root.locator("[data-recording-control-result]");
  await expect(stop).toBeDisabled();
  await root.getByRole("button", { name: "状態を照会", exact: true }).click();
  await expect(root.locator("[data-comparison]")).toHaveAttribute(
    "data-comparison",
    "matches",
    { timeout: 30000 },
  );
  // While recording, only stopping is offered.
  await expect(stop).toBeEnabled();
  await expect(reconfigure).toBeDisabled();
  await expect(resume).toBeDisabled();
  await expect(
    root.getByRole("button", { name: "初回設定と開始" }),
  ).toBeDisabled();
  await expect(root.locator("[data-recording-summary]")).toHaveAttribute(
    "data-recording-summary",
    "recording",
  );
  const headerStatus = page.locator("[data-recording-status]");
  await expect(headerStatus).toContainText(/記録中 · 照会 \d\d:\d\d/);

  // Stopping asks first; cancelling leaves the recording running.
  const confirm = page.getByRole("dialog", { name: "記録を停止しますか" });
  await stop.click();
  await expect(confirm).toContainText("欠測");
  await confirm.getByRole("button", { name: "キャンセル" }).click();
  await expect(confirm).toBeHidden();
  expect((await host(page)).calls).toEqual([]);
  await expect(stop).toBeEnabled();
  await stop.click();
  await confirm.getByRole("button", { name: "記録を停止する" }).click();
  await expect(result).toHaveAttribute("data-recording-control-result", "ok");
  await expect(result).toHaveAttribute("data-recording-control-action", "stop");
  await expect(result).toHaveText("記録を停止しました");
  await expect(
    root.locator('section[aria-label="Hostの別時点観測"]'),
  ).toContainText("join完了");
  await expect(stop).toBeDisabled();
  await expect(root.locator("[data-recording-summary]")).toHaveAttribute(
    "data-recording-summary",
    "stopped",
  );
  await expect(headerStatus).toContainText("記録停止中");
  await expect(reconfigure).toBeEnabled();
  await expect(resume).toBeEnabled();

  await reconfigure.click();
  await expect(result).toHaveAttribute(
    "data-recording-control-result",
    "failed",
  );
  await expect(root.getByRole("alert")).toHaveText(
    "計画の版がDBと合いません。Projectの計画のrevisionを上げてから適用してください",
  );
  await expect(reconfigure).toBeEnabled();
  // The mismatch error offers the way out: the recording plan (read-only here
  // because the Project is in preview).
  await expect(root.locator("[data-recording-usage]")).toContainText(
    "記録計画の操作",
  );
  const openPlan = root.getByRole("button", { name: "記録希望設定を開く" });
  await expect(openPlan).toBeVisible();
  await openPlan.click();
  const plan = page.getByRole("dialog", { name: "記録希望設定", exact: true });
  await expect(plan).toBeVisible();
  await expect(plan).toContainText("閲覧のみ");
  await expect(plan.getByRole("button", { name: "Projectに保存" })).toHaveCount(
    0,
  );
  await page.keyboard.press("Escape");
  await open(page);
  await root.getByRole("button", { name: "状態を照会", exact: true }).click();
  await expect(reconfigure).toBeEnabled({ timeout: 30000 });
  const before = (await host(page)).historyContexts;
  await reconfigure.click();
  await expect(result).toHaveAttribute("data-recording-control-result", "ok");
  await expect(result).toContainText("Projectの計画をDBに適用しました");
  await expect(result).toContainText("「記録を再開」で開始します");
  await expect
    .poll(async () => (await host(page)).historyContexts)
    .toBeGreaterThan(before);

  await expect(resume).toBeEnabled();
  await resume.click();
  await expect(result).toHaveAttribute(
    "data-recording-control-action",
    "resume",
  );
  await expect(result).toHaveText("記録を再開しました");
  await expect(
    root.locator('section[aria-label="Hostの別時点観測"]'),
  ).toContainText("run:2");
  await expect(stop).toBeEnabled();
  await expect(resume).toBeDisabled();
  expect((await host(page)).calls).toEqual([
    "recording_stop",
    "recording_reconfigure",
    "recording_reconfigure",
    "recording_resume",
  ]);
});

test("an administrator points the running recording at the edited Project", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 1000 });
  await mockNativeHost(page, "admin", {
    activation: "active",
    slotRevision: 1,
    failures: { recording_owner_rebind: ["busy"] },
  });
  const edited = structuredClone(planned);
  edited.manifest.projectRevision = 2;
  await page.goto("/");
  await openProject(page, file(edited));
  await open(page);
  const root = dialog(page);
  const rebind = root.locator("[data-recording-owner-rebind]");
  const slot = root.locator("[data-recording-slot]");
  await expect(rebind).toBeDisabled();
  await expect(slot).toHaveText("未照会");
  await root.getByRole("button", { name: "状態を照会", exact: true }).click();
  await expect(slot).toHaveAttribute("data-recording-slot", "installed", {
    timeout: 30000,
  });
  await expect(slot).toHaveText("対象のProject版: 1（現在のProject版: 2）");
  await expect(rebind).toBeEnabled();

  await rebind.click();
  await expect(root.getByRole("alert")).toHaveText(
    "記録操作画面の変更が終わっていません。変更を確定するか破棄してからやり直してください",
  );
  await expect(rebind).toBeEnabled();
  await rebind.click();
  await expect(root.locator("[data-recording-rebind-result]")).toHaveText(
    "記録操作の対象を現在のProjectに合わせました。記録は続いています",
  );
  // The slot is read again and now names the current revision.
  await expect(slot).toContainText("対象のProject版: 2（現在のProject版: 2）");
  await expect(slot).toContainText("現在のProjectと同じです");
  await expect(rebind).toBeDisabled();
  // The recording kept running.
  await expect(root.locator("[data-recording-stop]")).toBeEnabled();
  expect((await host(page)).calls).toEqual([
    "recording_owner_rebind",
    "recording_owner_rebind",
  ]);
});

test("an interrupted recording is shown and resumed after a failure", async ({
  page,
}) => {
  await mockNativeHost(page, "admin", {
    activation: "interrupted",
    failures: { recording_resume: ["hub_unavailable"] },
  });
  await page.goto("/");
  await openProject(page, file(planned));
  await open(page);
  const root = dialog(page);
  await root.getByRole("button", { name: "状態を照会", exact: true }).click();
  await expect(root.locator("[data-recording-interrupted]")).toContainText(
    "前回の記録は終了を確認できないまま中断しました",
    { timeout: 30000 },
  );
  const resume = root.locator("[data-recording-resume]");
  await expect(root.locator("[data-recording-summary]")).toHaveAttribute(
    "data-recording-summary",
    "interrupted",
  );
  await expect(root.locator("[data-recording-stop]")).toBeDisabled();
  await resume.click();
  await expect(root.getByRole("alert")).toHaveText(
    "Hubから現在値を取得できませんでした",
  );
  await expect(resume).toBeEnabled();
  await resume.click();
  await expect(root.locator("[data-recording-control-result]")).toHaveText(
    "記録を再開しました",
  );
  await expect(root.locator("[data-recording-interrupted]")).toHaveCount(0);
  expect((await host(page)).calls).toEqual([
    "recording_resume",
    "recording_resume",
  ]);
});

test("a viewer inspects but is not offered the first setup", async ({
  page,
}) => {
  await mockNativeHost(page, "viewer");
  await page.goto("/");
  await openProject(page, file(planned));
  // The header badge opens the dialog and says nothing was read yet.
  const headerStatus = page.locator("[data-recording-status]");
  await expect(headerStatus).toContainText("記録 未照会");
  await headerStatus.click();
  await expect(dialog(page)).toBeVisible();
  await expect(
    dialog(page).locator("[data-recording-summary]"),
  ).toHaveAttribute("data-recording-summary", "unread");
  await dialog(page)
    .getByRole("button", { name: "状態を照会", exact: true })
    .click();
  await expect(dialog(page).locator("[data-comparison]")).toHaveAttribute(
    "data-comparison",
    "notApplied",
  );
  await expect(
    dialog(page).getByRole("button", { name: "初回設定と開始" }),
  ).toHaveCount(0);
  await expect(
    dialog(page).locator(
      "[data-recording-stop], [data-recording-reconfigure], [data-recording-resume], [data-recording-owner-rebind]",
    ),
  ).toHaveCount(0);
  expect((await host(page)).setups).toEqual([]);
});

test("the desktop header keeps the recording badge to its content and clear of the mode and actions", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1100, height: 800 });
  await mockNativeHost(page, "admin");
  await page.goto("/");
  await openProject(page, file(planned));
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const headerStatus = page.locator("[data-recording-status]");
  await expect(headerStatus).toContainText("記録 未照会");
  const layout = await page.evaluate(() => {
    const box = (element: Element) => {
      const r = element.getBoundingClientRect();
      return { left: r.left, right: r.right, top: r.top, bottom: r.bottom };
    };
    const header = document.querySelector(".app-header")!;
    const button = document.querySelector("[data-recording-status]")!;
    return {
      header: box(header),
      button: box(button),
      badge: box(button.firstElementChild!),
      parts: [
        ...document.querySelector(".header-status")!.children,
        document.querySelector(".mode-tools")!,
        document.querySelector('[role="menubar"]')!,
        ...document.querySelector(".header-actions")!.children,
      ]
        // Closed menu popovers and empty slots are not on screen.
        .filter((part) => part.checkVisibility({ visibilityProperty: true }))
        .map(box)
        .filter((part) => part.right > part.left && part.bottom > part.top),
    };
  });
  // The global button width once stretched it across the whole status area.
  expect(layout.button.right - layout.button.left).toBeLessThanOrEqual(
    layout.badge.right - layout.badge.left + 4,
  );
  const { parts } = layout;
  for (const [i, a] of parts.entries()) {
    expect(a.left).toBeGreaterThanOrEqual(layout.header.left);
    expect(a.right).toBeLessThanOrEqual(layout.header.right);
    for (const b of parts.slice(i + 1))
      expect(
        a.right <= b.left ||
          b.right <= a.left ||
          a.bottom <= b.top ||
          b.bottom <= a.top,
      ).toBe(true);
  }
});

// Deleting the records past the retention period (historian-retention-
// compaction design §5.2).
const DAY = 86_400_000;
const NOW = Date.UTC(2026, 11, 17, 3);
const retention = {
  kind: "new",
  nowMs: NOW,
  cutoffMs: NOW - 30 * DAY,
  fenceMs: null,
  oldestMs: NOW - 40 * DAY,
  latestMs: NOW,
  policyId: "retention:default",
  retainForMs: 30 * DAY,
};
const local = (page: Page, ms: number) =>
  page.evaluate((ms) => new Date(ms).toLocaleString("ja-JP"), ms);
const requests = (page: Page) =>
  page.evaluate(() => (window as any).__recordingHost.retentionRequests);

async function openRetention(
  page: Page,
  start: Parameters<typeof mockNativeHost>[2],
  role: "admin" | "viewer" = "admin",
) {
  await page.setViewportSize({ width: 1440, height: 1000 });
  await mockNativeHost(page, role, start);
  await page.goto("/");
  await openProject(page, file(planned));
  await open(page);
  const root = dialog(page);
  await root.getByRole("button", { name: "状態を照会", exact: true }).click();
  await expect(root.locator("[data-comparison]")).toBeVisible();
  return root;
}

test("old records are deleted between a stop and a resume after a confirmation", async ({
  page,
}) => {
  const root = await openRetention(page, { activation: "active", retention });
  const section = root.locator("[data-recording-retention]");
  await expect(section).toContainText("30日");
  await expect(
    section.locator("[data-recording-retention-reach]"),
  ).toContainText(await local(page, retention.oldestMs));
  const button = section.getByRole("button", { name: "古い記録を消す" });
  await button.click();
  const confirm = page.getByRole("dialog", { name: "古い記録を消しますか" });
  await expect(confirm).toContainText(
    `${await local(page, retention.oldestMs)} から ${await local(page, retention.cutoffMs)} の前まで`,
  );
  await expect(confirm).toContainText("元に戻せません");
  await expect(confirm).toContainText("先に記録を止め、削除の後に再開します");
  await confirm.getByRole("button", { name: "キャンセル" }).click();
  expect((await host(page)).calls).toEqual([]);

  await page.evaluate(() => ((window as any).__recordingHost.hold = true));
  await button.click();
  await confirm.getByRole("button", { name: "消す", exact: true }).click();
  await expect(
    section.locator("[data-recording-retention-running]"),
  ).toContainText("記録の停止・古い記録の削除・記録の再開");
  // Nothing else starts meanwhile, also after the window is reopened.
  await expect(root.locator("[data-recording-resume]")).toBeDisabled();
  await root.getByRole("button", { name: "閉じる" }).click();
  await expect(root).toBeHidden();
  await open(page);
  await expect(
    section.locator("[data-recording-retention-running]"),
  ).toBeVisible();
  await expect(root.getByRole("button", { name: "状態を照会" })).toBeDisabled();
  await page.evaluate(() => (window as any).__recordingHost.release());

  const result = section.locator('[data-recording-retention-result="ok"]');
  await expect(result).toContainText("1,200 回分の記録を消しました");
  await expect(result).toContainText("記録を再開しました");
  expect((await host(page)).calls).toEqual(["recording_retention_run"]);
  expect(await requests(page)).toEqual([
    {
      kind: "new",
      confirmedCutoffMs: retention.cutoffMs,
      expectedFenceMs: null,
    },
  ]);
  // Read again: nothing is left to delete.
  await expect(
    section.locator("[data-recording-retention-blocked]"),
  ).toContainText("保持期間を過ぎた記録はありません");
  await expect(section.getByRole("button")).toBeDisabled();
});

test("a deletion left unfinished is ended by itself before recording again", async ({
  page,
}) => {
  const root = await openRetention(page, { activation: "active", retention });
  const section = root.locator("[data-recording-retention]");
  const unfinished = {
    ...retention,
    kind: "resume",
    jobId: "retention:a:1",
    cutoffMs: retention.oldestMs + DAY,
    deletedTicks: 512,
  };
  // The deletion fails with its job unfinished: no resume.
  await page.evaluate((unfinished) => {
    const h = (window as any).__recordingHost;
    h.outcome = {
      outcome: "failed",
      reason: "store_failed",
      deletedTicks: 512,
      fenceMs: null,
      jobPending: true,
      elapsedMs: 10,
    };
    h.retention = unfinished;
  }, unfinished);
  await section.getByRole("button", { name: "古い記録を消す" }).click();
  await page
    .getByRole("dialog", { name: "古い記録を消しますか" })
    .getByRole("button", { name: "消す", exact: true })
    .click();
  await expect(
    section.locator('[data-recording-retention-result="failed"]'),
  ).toContainText("記録を再開できません");
  expect((await host(page)).calls).toEqual(["recording_retention_run"]);

  await expect(
    section.locator("[data-recording-retention-pending]"),
  ).toContainText("512 回分");
  await page.evaluate(
    () => ((window as any).__recordingHost.outcome = undefined),
  );
  await section.getByRole("button", { name: "前の削除を終える" }).click();
  const confirm = page.getByRole("dialog", { name: "前の削除を終えますか" });
  await expect(confirm).toContainText(await local(page, unfinished.cutoffMs));
  await expect(confirm).toContainText("削除の後も止まったままです");
  await confirm.getByRole("button", { name: "前の削除を終える" }).click();
  await expect(
    section.locator('[data-recording-retention-result="ok"]'),
  ).toContainText("記録は止まったままです");
  expect((await requests(page)).at(-1)).toEqual({
    kind: "resume",
    jobId: unfinished.jobId,
    cutoffMs: unfinished.cutoffMs,
  });
  // A new deletion is offered again, and asks again.
  await expect(
    section.getByRole("button", { name: "古い記録を消す" }),
  ).toBeEnabled();
  await root.locator("[data-recording-resume]").click();
  await expect(
    root.locator('[data-recording-control-action="resume"]'),
  ).toContainText("記録を再開しました");
});

test("a recording that does not stop loses nothing, and one that does is resumed", async ({
  page,
}) => {
  const root = await openRetention(page, {
    activation: "active",
    retention,
    failures: {
      recording_stop: ["failed"],
      recording_retention_run: ["retention_changed"],
    },
  });
  const section = root.locator("[data-recording-retention]");
  const result = section.locator('[data-recording-retention-result="failed"]');
  const start = async () => {
    await section.getByRole("button", { name: "古い記録を消す" }).click();
    await page
      .getByRole("dialog", { name: "古い記録を消しますか" })
      .getByRole("button", { name: "消す", exact: true })
      .click();
  };
  await start();
  await expect(result).toContainText("何も消していません");
  await expect(result).not.toContainText("再開しました");
  await start();
  await expect(result).toContainText("記録DBの状態が変わった");
  await expect(result).toContainText("記録を再開しました");
});

test("only the confirmed recording is stopped, and a resume that waits is not called done", async ({
  page,
}) => {
  const root = await openRetention(page, { activation: "active", retention });
  const section = root.locator("[data-recording-retention]");
  const confirm = page.getByRole("dialog", { name: "古い記録を消しますか" });
  const button = section.getByRole("button", { name: "古い記録を消す" });
  await button.click();
  // Recording a ended and recording b began after the confirmation opened.
  await page.evaluate(() => (window as any).__recordingHost.activations++);
  await confirm.getByRole("button", { name: "消す", exact: true }).click();
  await expect(
    section.locator('[data-recording-retention-result="failed"]'),
  ).toContainText("別の記録に替わった");

  // Confirmed again for b; its resume does not reach running.
  await page.evaluate(() => ((window as any).__recordingHost.starting = true));
  await button.click();
  await confirm.getByRole("button", { name: "消す", exact: true }).click();
  const result = section.locator('[data-recording-retention-result="ok"]');
  await expect(result).toContainText("まだ始まっていません");
  await expect(result).not.toContainText("再開しました");
  await expect(root.locator("[data-recording-summary]")).toHaveAttribute(
    "data-recording-summary",
    "stopped",
  );
});

test("a viewer is not offered the deletion", async ({ page }) => {
  const root = await openRetention(
    page,
    { activation: "active", retention },
    "viewer",
  );
  await expect(root.locator("[data-recording-retention]")).toHaveCount(0);
});
