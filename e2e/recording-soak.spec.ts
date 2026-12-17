import { expect, test } from "@playwright/test";
import {
  appProcesses,
  fullest,
  notRecording,
  parseProbe,
  readUsage,
  slope,
  summarize,
  unreadUsage,
  USAGE_LIMITS,
} from "../scripts/recording-soak/lib.mjs";

// The measurements of the 24-hour recording test
// (docs/engineering/recording-soak.md).

test("the usage of the ledger and the receiver is read from the page", async ({
  page,
}) => {
  await page.goto("/");
  const cdp = await page.context().newCDPSession(page);
  const send = (method: string, params: object) =>
    cdp.send(method as never, params as never) as Promise<any>;
  expect(await readUsage(send)).toEqual([]);

  // The production native port over the controlled registry harness.
  const published = await page.evaluate(async () => {
    const load = (path: string) => import(path);
    const { createNativeRecordingHost } = await load(
      "/src/lib/__fixtures__/recording-native-host.ts",
    );
    const { createNativeRecordingPortV2 } = await load(
      "/src/native/recording/port.ts",
    );
    const { DEFAULT_LIMITS: receiver } = await load(
      "/src/lib/recording-wire-receiver/core.ts",
    );
    const { DEFAULT_LIMITS: ledger } = await load(
      "/src/lib/recording-wire-delivery-ledger/core.ts",
    );
    const handlers: ((event: unknown) => void)[] = [];
    const host = createNativeRecordingHost((_: string, payload: unknown) =>
      handlers.forEach((h) => h({ payload })),
    );
    const slot = await host.invoke("recording_slot", {});
    const native = createNativeRecordingPortV2({
      invoke: host.invoke,
      listen: async (_: string, handler: (event: unknown) => void) => {
        handlers.push(handler);
        return () => {};
      },
      scope: slot.scope,
      access: "mutation",
    });
    await native.start();
    (window as any).__soakPort = native;
    const { usage, scope } = native.port.current();
    return {
      usage,
      owner: scope.ownerEpoch,
      limits: { receiver, ledger },
    };
  });
  const roots = await readUsage(send);
  expect(roots).toHaveLength(1);
  expect(unreadUsage(roots)).toEqual([]);
  expect(roots[0]).toMatchObject({
    owner: String(published.owner),
    receiver: published.usage.receiver,
  });
  expect(published.usage.receiver.snapshotBytes).toBeGreaterThan(0);
  expect(fullest(roots)!.ratio).toBeGreaterThan(0);

  // The script's limits are the app's.
  const { receiver, ledger } = published.limits;
  expect(USAGE_LIMITS.receiver).toEqual(receiver);
  const { inspectionIdsUsed, inspectionAttemptsUsed, ...same } =
    USAGE_LIMITS.ledger;
  expect(ledger).toMatchObject({
    ...same,
    inspectionIds: inspectionIdsUsed,
    inspectionAttempts: inspectionAttemptsUsed,
  });
});

const load = (session: string, rows: number, series = 5, period = 1000) =>
  Array.from(
    { length: series },
    (_, i) =>
      `series session=${session} series=s${i} name=Tank 1 Level type=number period_ms=${period} rows=${rows} valued=${rows} expected_ticks=${rows + 1}\n`,
  ).join("");
const probe = (
  rows: number,
  bytes: number,
  extra = "",
  lines = load("session:a", rows),
) =>
  parseProbe(`file=store.sqlite3 bytes=${bytes}
file=store.sqlite3-wal missing
session=session:old state=closed ticks=5 plan=p@1 start=- frontier=- end=-
session=session:a state=active ticks=${rows} plan=p@1 start=- frontier=- end=-
series session=session:old series=s name=Old period_ms=1000 rows=5 valued=5 expected_ticks=50
${lines}quality session=session:a series=s quality=good source=real reason=- rows=${rows}
${extra}blank_runs=0
gaps=0 gap_ms=0
`);

test("the probe's lines are read, names with spaces whole", () => {
  const read = probe(10, 1000);
  expect(read.files).toEqual({
    "store.sqlite3": 1000,
    "store.sqlite3-wal": 0,
  });
  expect(read.series[1]).toMatchObject({ name: "Tank 1 Level", rows: "10" });
  expect(read).toMatchObject({ gaps: 0, gapMs: 0, blankRuns: 0 });
  expect(
    parseProbe("status session=s state=active ticks=3 frontier_ms=1 age_ms=250")
      .status,
  ).toMatchObject({ session: "s", state: "active", age_ms: "250" });
});

test("a recording that does not go on is told", () => {
  const status = { session: "s", state: "active", age_ms: "900" };
  expect(notRecording(status)).toBeNull();
  expect(notRecording({ ...status, age_ms: "16000" })).toContain("16 秒");
  expect(notRecording({ ...status, age_ms: "-16000" })).toContain("時計");
  expect(notRecording({ ...status, state: "closed" })).toContain("止まって");
  expect(notRecording({ ...status, age_ms: "-" })).not.toBeNull();
  expect(notRecording({ session: "-", state: "none" })).not.toBeNull();
  expect(notRecording(null)).not.toBeNull();
});

test("only the app's own WebView2 processes are counted", () => {
  const p = (pid: number, parent: number, name: string, created: number) => ({
    pid,
    parent,
    name,
    created,
    workingSet: 10,
    handles: 1,
  });
  const app = p(1, 0, "banto-scada-desktop.exe", 100);
  const all = [
    app,
    p(2, 1, "msedgewebview2.exe", 101),
    p(3, 2, "msedgewebview2.exe", 102),
    p(4, 9, "msedgewebview2.exe", 102),
    // Its parent's ID was reused by the app.
    p(5, 1, "msedgewebview2.exe", 50),
    p(6, 1, "other.exe", 103),
  ];
  expect(appProcesses(all, app)).toEqual({
    count: 3,
    workingSet: 30,
    handles: 3,
  });
});

const HOUR = 3_600_000;
const used = (snapshotRevisions: number) => {
  const zeros = (limits: object) =>
    Object.fromEntries(Object.keys(limits).map((key) => [key, 0]));
  const receiver = { ...zeros(USAGE_LIMITS.receiver), snapshotRevisions };
  return [{ owner: "o", ledger: zeros(USAGE_LIMITS.ledger), receiver }];
};
const day = (change: (hour: number) => object = () => ({})) =>
  Array.from({ length: 25 }, (_, hour) => ({
    kind: "full",
    at: hour * HOUR,
    status: { session: "session:a" },
    walBytes: 4e6,
    probe: probe(1 + hour * 3600, 5000 + Math.round(hour * 18000 * 1174.4)),
    app: { workingSet: 5e8 },
    freeMemory: 8e9,
    usage: used(1),
    ...change(hour),
  }));
/** The looks of every minute between the full measurements. */
const everyMinute = (samples: any[]) =>
  samples.flatMap((s, i) => [
    s,
    ...(i + 1 < samples.length
      ? Array.from({ length: 59 }, (_, m) => ({
          kind: "minute",
          at: s.at + (m + 1) * 60_000,
          status: s.status,
        }))
      : []),
  ]);
const verdicts = (samples: object[], alerts = 0) =>
  Object.fromEntries(
    summarize(everyMinute(samples), alerts).map((c: any) => [c.name, c.ok]),
  );

test("a clean day passes and each failure is told apart", () => {
  expect(slope([[0, 1], [1, 3], [2, 5]])).toBe(2); // prettier-ignore
  expect(verdicts(day())).toEqual({
    時間: true,
    警告: true,
    計測の抜け: true,
    記録の連続: true,
    行数: true,
    運転条件: true,
    欠測: true,
    無値: true,
    DBの増分: true,
    WALの最大: null,
    メモリ: true,
    "receiver・台帳": true,
  });
  expect(verdicts(day(), 1)["警告"]).toBe(false);
  expect(verdicts(day().slice(0, 20))["時間"]).toBe(false);
  // 20 MB an hour in the later half passes 8 GB in 30 days.
  const leak = day((h) => ({ app: { workingSet: 5e8 + h * 2e7 } }));
  expect(verdicts(leak)["メモリ"]).toBe(false);
  const big = day((h) => ({ probe: probe(1 + h * 3600, h * 18000 * 1500) }));
  expect(verdicts(big)["DBの増分"]).toBe(false);
  const full = day(() => ({
    usage: used(64),
  }));
  expect(verdicts(full)["receiver・台帳"]).toBe(false);
  // Unread measurements are not a pass.
  const unread = verdicts(day(() => ({ usage: null, app: null, probe: null })));
  expect(unread).toMatchObject({
    記録: null,
    DBの増分: null,
    メモリ: null,
    "receiver・台帳": null,
  });

  // A clean run of another load, or a short one, is a rehearsal.
  const other = (series: number, period: number) =>
    verdicts(
      day((h) => {
        const rows = 1 + h * 3600;
        return {
          probe: probe(rows, 5000, "", load("session:a", rows, series, period)),
        };
      }),
    );
  expect(other(5, 1000)).toMatchObject({ 運転条件: true });
  expect(other(1, 1000)).toMatchObject({ 行数: true, 運転条件: false });
  expect(other(5, 2000)).toMatchObject({ 行数: true, 運転条件: false });
  expect(verdicts(day().slice(0, 20))["運転条件"]).toBe(false);
  // 24 hours exactly are enough, a moment less is not.
  const cut = day();
  cut[24].at -= 1;
  expect(verdicts(cut)).toMatchObject({ 時間: false, 運転条件: false });
  const short = summarize(everyMinute(day().slice(0, 2)), 0, 1);
  expect(short.find((c: any) => c.name === "運転条件")!.ok).toBe(false);

  // One later reading failed: what was read before is not a pass.
  const lost = (hour: number, change: object) =>
    verdicts(day((h) => (h === hour ? change : {})));
  expect(lost(24, { usage: null })["receiver・台帳"]).toBeNull();
  const partial = used(1);
  delete (partial[0].ledger as any).readBytes;
  expect(lost(12, { usage: partial })["receiver・台帳"]).toBeNull();
  // A limit known to be reached fails whatever else was not read.
  const worst = day((h) => ({ usage: h === 3 ? used(64) : null }));
  expect(verdicts(worst)["receiver・台帳"]).toBe(false);
  expect(lost(20, { app: null })["メモリ"]).toBeNull();
  expect(lost(24, { probe: null })).toMatchObject({
    記録の連続: null,
    行数: null,
    欠測: null,
    無値: null,
    DBの増分: null,
  });
  // The PC slept: no look for an hour.
  expect(
    Object.fromEntries(summarize(day(), 0).map((c: any) => [c.name, c.ok])),
  ).toMatchObject({ 計測の抜け: null });

  const last = day();
  last[24].probe = probe(
    1 + 24 * 3600,
    5000 + Math.round(24 * 18000 * 1174.4),
    "quality session=session:a series=s quality=bad source=real reason=sourceUnavailable rows=7\ngap session=session:a reason=samplingMissed from=x to=y ms=3000\n",
  );
  expect(verdicts(last)).toMatchObject({ 欠測: false, 無値: null });
});

test("a recording stopped and resumed between two looks is not continuous", () => {
  // Both looks saw an active session with a fresh tick; the gap is in the
  // session that ended.
  const resumed = parseProbe(`file=store.sqlite3 bytes=100
session=session:old state=closed ticks=5 plan=p@1 start=- frontier=- end=-
session=session:a state=closed ticks=100 plan=p@1 start=- frontier=- end=-
session=session:b state=active ticks=100 plan=p@1 start=- frontier=- end=-
series session=session:old series=s name=Tank rows=5 expected_ticks=50
series session=session:a series=s name=Tank rows=100 expected_ticks=100
series session=session:b series=s name=Tank rows=100 expected_ticks=100
blank_runs=0
gaps=1 gap_ms=3000
gap session=session:a reason=samplingMissed from=x to=y ms=3000
`);
  const samples = day((h) =>
    h === 24 ? { probe: resumed, status: { session: "session:b" } } : {},
  );
  expect(verdicts(samples)).toMatchObject({
    記録の連続: false,
    行数: true,
    欠測: false,
  });
  // Also when the sessions were never seen by a look.
  samples[24].status = { session: "session:a" };
  expect(verdicts(samples)["記録の連続"]).toBe(false);
});
