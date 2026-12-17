// What the 24-hour recording test (C6 plan §4.1) reads and how it is judged.
// Nothing here starts, stops or changes the app, the Hub or the record DB.

/** Limits of one receiver and one delivery ledger: the defaults of
 * `recording-wire-receiver/core.ts` and `recording-wire-delivery-ledger/core.ts`. */
export const USAGE_LIMITS = {
  receiver: {
    attachIds: 4096,
    controlIds: 4096,
    snapshotRevisions: 64,
    snapshotBytes: 8 * 1024 * 1024,
    callBytes: 8 * 1024 * 1024,
  },
  ledger: {
    mutationBytes: 6 * 1024 * 1024,
    readBytes: 2 * 1024 * 1024,
    observationBytes: 4 * 1024 * 1024,
    mutationIds: 4096,
    readIds: 4096,
    inspectionIdsUsed: 4096,
    inspectionAttemptsUsed: 4096,
    observationTargets: 4096,
    observationQueries: 4096,
  },
};

/** A tick older than this means that the recording does not go on (1 s period). */
export const STALE_MS = 15_000;
/** Measured in C5-6 §3.10: the basis of the plan's 507 MB a day. */
export const BYTES_PER_ROW = 1174.4;

/** The `key=value` lines of `recording_db_stats`; a value ends where the next
 * key begins, so names with spaces stay whole. */
export function parseProbe(text) {
  const out = { files: {}, series: [], quality: [], gap: [], blank: [] };
  for (const line of text.split(/\r?\n/)) {
    const fields = {};
    for (const m of line.matchAll(/(\w+)=(.*?)(?= \w+=|$)/g))
      fields[m[1]] = m[2];
    const kind = line.split(/[ =]/, 1)[0];
    if (kind === "file")
      out.files[fields.file.split(" ")[0]] = Number(fields.bytes ?? 0);
    else if (kind === "series" || kind === "quality" || kind === "blank")
      out[kind].push(fields);
    else if (kind === "gap") out.gap.push(fields);
    else if (kind === "gaps") {
      out.gaps = Number(fields.gaps);
      out.gapMs = Number(fields.gap_ms);
    } else if (kind === "blank_runs") out.blankRuns = Number(fields.blank_runs);
    else if (kind === "status") out.status = fields;
    else if (kind === "session") (out.sessions ??= []).push(fields);
  }
  return out;
}

/** Why the recording is not going on, or null. */
export function notRecording(status) {
  if (!status) return "記録DBの状態を読めません";
  if (status.state === "none") return "記録が一度も始まっていません";
  if (status.state !== "active")
    return `記録が止まっています（${status.state}、session ${status.session}）`;
  const age = Number(status.age_ms);
  if (!Number.isFinite(age)) return "最後の記録の時刻を読めません";
  if (age > STALE_MS)
    return `新しい値が ${Math.round(age / 1000)} 秒保存されていません（session ${status.session}）`;
  if (age < -STALE_MS)
    return `最後の記録が今の時刻より ${Math.round(-age / 1000)} 秒先です。時計が戻っています`;
  return null;
}

/** The app's process and the WebView2 processes under it. A parent's ID can be
 * reused, so a child must not be older than its parent. */
export function appProcesses(processes, root) {
  const found = [root];
  for (const parent of found)
    for (const p of processes)
      if (
        p.parent === parent.pid &&
        p.created >= parent.created &&
        p.name.toLowerCase() === "msedgewebview2.exe" &&
        !found.includes(p)
      )
        found.push(p);
  return {
    count: found.length,
    workingSet: found.reduce((n, p) => n + p.workingSet, 0),
    handles: found.reduce((n, p) => n + p.handles, 0),
  };
}

// Runs in the page over every plain object: the states the native recording
// port published (`PortStateV2`). Only own data properties are read, so no
// getter of the app runs.
function collectUsage() {
  const own = (o, key) => Object.getOwnPropertyDescriptor(o, key)?.value;
  const found = [];
  for (const o of this) {
    try {
      const usage = own(o, "usage");
      if (own(o, "version") !== 2 || !own(o, "display") || !usage) continue;
      const ledger = own(usage, "ledger");
      const receiver = own(usage, "receiver");
      if (!ledger || !receiver) continue;
      found.push({
        owner: String(own(own(o, "scope") ?? {}, "ownerEpoch") ?? "-"),
        subscription: String(own(o, "subscription")),
        ledger,
        receiver,
      });
    } catch {
      /* not one of ours */
    }
  }
  return found;
}

/**
 * The usage of the ledger and the receiver of every recording root the page
 * still holds, the largest value of each. `send` is one CDP session's
 * `(method, params) => Promise<result>`. The app offers no way to read these
 * (C6 plan §1.4), so they are found on the page's heap. That collects garbage
 * first: read the memory before this.
 */
export async function readUsage(send) {
  const objectGroup = "recording-soak";
  try {
    const { result } = await send("Runtime.evaluate", {
      expression: "Object.prototype",
      objectGroup,
    });
    const { objects } = await send("Runtime.queryObjects", {
      prototypeObjectId: result.objectId,
      objectGroup,
    });
    const answer = await send("Runtime.callFunctionOn", {
      objectId: objects.objectId,
      functionDeclaration: collectUsage.toString(),
      returnByValue: true,
    });
    if (answer.exceptionDetails) throw Error("usage could not be read");
    const roots = new Map();
    for (const { owner, subscription, ...usage } of answer.result.value) {
      const seen = roots.get(owner) ?? { owner, ledger: {}, receiver: {} };
      roots.set(owner, seen);
      if (subscription === "attached") seen.attached = true;
      for (const part of ["ledger", "receiver"])
        for (const [key, value] of Object.entries(usage[part]))
          if (typeof value === "number")
            seen[part][key] = Math.max(seen[part][key] ?? 0, value);
    }
    return [...roots.values()];
  } finally {
    await send("Runtime.releaseObjectGroup", { objectGroup }).catch(() => {});
  }
}

/** The fullest limit of `roots`: `{ name, used, limit, ratio }`, or null. */
export function fullest(roots) {
  let top = null;
  for (const root of roots ?? [])
    for (const part of ["receiver", "ledger"])
      for (const [key, limit] of Object.entries(USAGE_LIMITS[part])) {
        const used = root[part][key] ?? 0;
        if (!top || used / limit > top.ratio)
          top = { name: `${part}.${key}`, used, limit, ratio: used / limit };
      }
  return top;
}

/** Least-squares slope of `[x, y]` points, or null without two times. */
export function slope(points) {
  const n = points.length;
  const mx = points.reduce((s, p) => s + p[0], 0) / n;
  const my = points.reduce((s, p) => s + p[1], 0) / n;
  const xx = points.reduce((s, p) => s + (p[0] - mx) ** 2, 0);
  if (!xx) return null;
  return points.reduce((s, p) => s + (p[0] - mx) * (p[1] - my), 0) / xx;
}

const HOUR = 3_600_000;
const mb = (bytes) => `${(bytes / 1e6).toFixed(1)} MB`;

/**
 * Compares the samples with the plan's criteria (§4.1). `ok` is null where the
 * samples cannot tell. `hours` is the length the test was meant to have.
 */
export function summarize(samples, alerts, hours = 24) {
  const checks = [];
  const add = (name, ok, text) => checks.push({ name, ok, text });
  const full = samples.filter((s) => s.kind === "full");
  const first = full[0];
  const last = full.at(-1);
  if (!last) return [{ name: "計測", ok: null, text: "計測がありません" }];
  const span = last.at - first.at;
  add(
    "時間",
    span >= hours * HOUR - 60_000,
    `${(span / HOUR).toFixed(2)} 時間（予定 ${hours} 時間、全項目の計測 ${full.length} 回）`,
  );
  add("警告", alerts === 0, `${alerts} 件`);

  const probe = [...full].reverse().find((s) => s.probe?.series?.length)?.probe;
  if (!probe) add("記録", null, "DBを読めた計測がありません");
  else {
    // The newest session; a second one means that the recording was resumed.
    const session = probe.sessions?.at(-1)?.session;
    const series = probe.series.filter((s) => s.session === session);
    const off = series.map((s) => Number(s.rows) - Number(s.expected_ticks));
    add(
      "行数",
      series.length > 0 && off.every((n) => Math.abs(n) <= 2),
      `${series.length} 系列、期待との差 ${off.join(", ")}`,
    );
    const gaps = probe.gap.filter((g) => g.session === session);
    add(
      "欠測",
      gaps.length === 0,
      `${gaps.length} 件、合計 ${gaps.reduce((n, g) => n + Number(g.ms), 0)} ms`,
    );
    const blank = {};
    for (const q of probe.quality)
      if (q.session === session && q.reason !== "-")
        blank[q.reason] = (blank[q.reason] ?? 0) + Number(q.rows);
    const reasons = Object.entries(blank);
    add(
      "無値",
      reasons.length ? null : true,
      reasons.length
        ? `${reasons.map(([r, n]) => `${r} ${n} 行`).join("、")}（区間を Hub のログと突き合わせる）`
        : "なし",
    );
  }

  const rows = (s) =>
    s.probe?.series?.reduce((n, r) => n + Number(r.rows), 0) ?? null;
  const sized = full.filter((s) => s.probe?.series);
  const [a, b] = [sized[0], sized.at(-1)];
  const grown = a && b ? rows(b) - rows(a) : 0;
  if (grown <= 0) add("DBの増分", null, "行の増えた計測がありません");
  else {
    const bytes =
      b.probe.files["store.sqlite3"] - a.probe.files["store.sqlite3"];
    const expected = grown * BYTES_PER_ROW;
    add(
      "DBの増分",
      Math.abs(bytes / expected - 1) <= 0.2,
      `${mb(bytes)}（${grown} 行の見込み ${mb(expected)} の ${((bytes / expected) * 100).toFixed(0)}%）`,
    );
  }
  add(
    "WALの最大",
    null,
    mb(Math.max(0, ...samples.map((s) => s.walBytes ?? 0))),
  );

  const memory = full.filter(
    (s) => s.app && s.at >= first.at + span / 2 && s.freeMemory,
  );
  const perMs =
    memory.length >= 3
      ? slope(memory.map((s) => [s.at, s.app.workingSet]))
      : null;
  if (perMs === null) add("メモリ", null, "後半の計測が 3 回ありません");
  else {
    const month = perMs * 30 * 24 * HOUR;
    const free = memory.at(-1).freeMemory;
    add(
      "メモリ",
      month <= free,
      `後半の傾き ${mb(perMs * HOUR)}/時、30日で ${mb(month)}（空き ${mb(free)}）`,
    );
  }

  const usages = full.map((s) => fullest(s.usage)).filter(Boolean);
  const top = usages.sort((x, y) => y.ratio - x.ratio)[0];
  add(
    "receiver・台帳",
    top ? top.ratio < 1 : null,
    top
      ? `最大 ${top.name} ${top.used} / ${top.limit}（${(top.ratio * 100).toFixed(1)}%）、読めた計測 ${usages.length} / ${full.length} 回`
      : "使用量を読めた計測がありません",
  );
  return checks;
}
