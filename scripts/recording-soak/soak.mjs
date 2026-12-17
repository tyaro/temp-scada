// The measurements of the 24-hour recording test (C6-1, C6 plan §4.1).
//
//   node scripts/recording-soak/soak.mjs run [--hours 24] [--out <dir>]
//        [--data <dir>] [--cdp 9222] [--probe <exe>] [--pid <app>]
//   node scripts/recording-soak/soak.mjs summary <dir>
//
// Every minute: whether the recording goes on, and the DB, WAL and free space.
// Every hour, at the start and at the end (Ctrl+C ends it early): everything.
// It only reads. How to run it: docs/engineering/recording-soak.md
import { execFile } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readdirSync } from "node:fs";
import { readFileSync, statSync } from "node:fs";
import { statfs } from "node:fs/promises";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import {
  appProcesses,
  fullest,
  notRecording,
  parseProbe,
  readUsage,
  summarize,
  unreadUsage,
} from "./lib.mjs";

const MINUTE = 60_000;
const APP = "banto-scada-desktop.exe";
const { values: options, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    hours: { type: "string", default: "24" },
    out: { type: "string" },
    data: { type: "string" },
    cdp: { type: "string", default: "9222" },
    probe: {
      type: "string",
      default: "target/debug/examples/recording_db_stats.exe",
    },
    pid: { type: "string" },
  },
});
const [command, dir] = positionals;

const jst = (ms) =>
  new Date(ms).toLocaleString("sv-SE", { timeZone: "Asia/Tokyo" }) + " JST";
const message = (error) =>
  String(error?.message ?? error)
    .trim()
    .split(/\r?\n/, 1)[0];

function run(file, args, timeout = 5 * MINUTE) {
  return new Promise((done, fail) =>
    execFile(
      file,
      args,
      { encoding: "buffer", timeout, windowsHide: true, maxBuffer: 1 << 26 },
      (error, stdout, stderr) =>
        error ? fail(Error(decode(stderr) || message(error))) : done(stdout),
    ),
  );
}
/** Windows tools answer in the console's code page. */
function decode(bytes) {
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return new TextDecoder("shift_jis").decode(bytes);
  }
}
const size = (path) => statSync(path, { throwIfNoEntry: false })?.size ?? 0;

async function processes() {
  const script = `$ProgressPreference='SilentlyContinue'
[Console]::OutputEncoding=[Text.Encoding]::UTF8
$p=Get-CimInstance Win32_Process -Filter "Name='${APP}' OR Name='msedgewebview2.exe'" | ForEach-Object {
 [pscustomobject]@{pid=[long]$_.ProcessId;parent=[long]$_.ParentProcessId;name=$_.Name;created=$_.CreationDate.Ticks/10000;workingSet=[long]$_.WorkingSetSize;handles=[long]$_.HandleCount}}
$m=Get-CimInstance Win32_OperatingSystem
[pscustomobject]@{processes=@($p);freeMemory=[long]$m.FreePhysicalMemory*1024} | ConvertTo-Json -Depth 3 -Compress`;
  const encoded = Buffer.from(script, "utf16le").toString("base64");
  const answer = JSON.parse(
    decode(
      await run("powershell.exe", [
        "-NoProfile",
        "-NonInteractive",
        "-EncodedCommand",
        encoded,
      ]),
    ),
  );
  const roots = answer.processes.filter(
    (p) =>
      p.name.toLowerCase() === APP &&
      (!options.pid || p.pid === Number(options.pid)),
  );
  if (roots.length > 1)
    throw Error(`${APP} が ${roots.length} 個あります。--pid で選んでください`);
  return {
    freeMemory: answer.freeMemory,
    app: roots[0] ? appProcesses(answer.processes, roots[0]) : null,
  };
}

/** One CDP session of `url` as `send`, closed after `use`. */
async function withPage(url, use) {
  const socket = new WebSocket(url);
  await new Promise((done, fail) => {
    socket.onopen = done;
    socket.onerror = () => fail(Error("画面に接続できません"));
  });
  const waiting = new Map();
  const end = () => {
    for (const { fail } of waiting.values()) fail(Error("接続が切れました"));
    waiting.clear();
  };
  const timer = setTimeout(() => (end(), socket.close()), 2 * MINUTE);
  socket.onclose = end;
  socket.onmessage = ({ data }) => {
    const { id, result, error } = JSON.parse(data);
    const call = waiting.get(id);
    waiting.delete(id);
    if (error) call?.fail(Error(error.message));
    else call?.done(result);
  };
  let last = 0;
  const send = (method, params = {}) =>
    new Promise((done, fail) => {
      waiting.set(++last, { done, fail });
      socket.send(JSON.stringify({ id: last, method, params }));
    });
  try {
    return await use(send);
  } finally {
    clearTimeout(timer);
    socket.close();
  }
}

async function usage() {
  const port = Number(options.cdp);
  const list = await fetch(`http://127.0.0.1:${port}/json/list`, {
    signal: AbortSignal.timeout(10_000),
  }).catch(() => {
    throw Error(`デバッグポート ${port} に接続できません`);
  });
  const found = [];
  for (const page of await list.json())
    if (page.type === "page" && page.webSocketDebuggerUrl)
      found.push(...(await withPage(page.webSocketDebuggerUrl, readUsage)));
  if (!found.length) throw Error("記録操作の受付が画面にありません");
  return found;
}

async function measure() {
  const hours = Number(options.hours);
  if (!(hours > 0)) throw Error("--hours は正の数にしてください");
  const local = process.env.LOCALAPPDATA;
  const data = options.data ?? (local && join(local, "temp-scada"));
  if (!data) throw Error("--data を指定してください");
  const probe = resolve(options.probe);
  if (!existsSync(probe))
    throw Error(
      "DB probe がありません。cargo build --locked -p scada-host --example recording_db_stats を先に実行してください",
    );
  const store = join(data, "historian");
  if (!existsSync(join(store, "store.sqlite3")))
    throw Error(`記録DBがありません: ${store}`);
  const started = Date.now();
  const out = resolve(
    options.out ??
      join(
        "target",
        "recording-soak",
        new Date(started).toISOString().slice(0, 19).replaceAll(":", ""),
      ),
  );
  if (existsSync(join(out, "samples.jsonl")))
    throw Error(`計測の結果が既にあります: ${out}`);
  mkdirSync(out, { recursive: true });

  const log = (text) => {
    const line = `${jst(Date.now())} ${text}`;
    console.log(line);
    appendFileSync(join(out, "log.txt"), line + "\n");
  };
  const alerting = new Map();
  let session;
  /** One loud line when `key` begins, again each hour, and when it ends. */
  const alert = (key, text) => {
    const before = alerting.get(key);
    if (!text) {
      if (before) log(`---- 解消: ${before.text}`);
      alerting.delete(key);
      return;
    }
    if (before && Date.now() - before.at < 60 * MINUTE) return;
    alerting.set(key, { text, at: Date.now() });
    const line = `!!!! 警告: ${text}`;
    log(line + "\u0007");
    appendFileSync(join(out, "ALERT.txt"), `${jst(Date.now())} ${line}\n`);
  };
  const attempt = async (sample, key, read) => {
    try {
      return await read();
    } catch (error) {
      (sample.errors ??= {})[key] = message(error);
      return null;
    }
  };

  async function take(kind) {
    const sample = { kind, at: Date.now() };
    const status = await attempt(sample, "status", async () =>
      parseProbe(decode(await run(probe, ["--status", store]))),
    );
    sample.status = status?.status ?? null;
    alert("recording", notRecording(sample.status));
    const now = sample.status?.session;
    if (now && session && now !== session) {
      // Stopped and resumed between two looks: told once for each.
      alerting.delete("session");
      alert(
        "session",
        `記録が止まり、別の session で再開しています（${session} → ${now}）`,
      );
    }
    session = now ?? session;
    sample.dbBytes = size(join(store, "store.sqlite3"));
    sample.walBytes = size(join(store, "store.sqlite3-wal"));
    sample.freeDisk = await attempt(sample, "disk", async () => {
      const fs = await statfs(data);
      return fs.bavail * fs.bsize;
    });
    if (kind === "full") {
      const alarms = join(data, "alarms");
      sample.alarmBytes = existsSync(alarms)
        ? readdirSync(alarms).reduce((n, f) => n + size(join(alarms, f)), 0)
        : 0;
      // Before the usage, which collects the page's garbage.
      const memory = await attempt(sample, "memory", processes);
      sample.app = memory?.app ?? null;
      sample.freeMemory = memory?.freeMemory ?? null;
      alert("app", memory && !memory.app ? `${APP} が動いていません` : null);
      sample.probe = await attempt(sample, "probe", async () =>
        parseProbe(decode(await run(probe, [store]))),
      );
      sample.usage = await attempt(sample, "usage", usage);
      const unread = unreadUsage(sample.usage);
      if (unread.length)
        (sample.errors ??= {}).usage = `無い項目 ${unread.join(", ")}`;
      const top = fullest(sample.usage);
      alert(
        "usage",
        top && top.ratio >= 0.8
          ? `${top.name} が上限の ${(top.ratio * 100).toFixed(0)}% です`
          : null,
      );
      sample.clock = await attempt(sample, "clock", async () =>
        decode(await run("w32tm.exe", ["/query", "/status"], MINUTE)).trim(),
      );
      const mb = (n) => (n == null ? "?" : `${(n / 1e6).toFixed(0)}MB`);
      log(
        [
          `記録 ${sample.status?.state ?? "?"} ticks=${sample.status?.ticks ?? "?"}`,
          `欠測 ${sample.probe?.gaps ?? "?"}件`,
          `無値 ${sample.probe?.blankRuns ?? "?"}区間`,
          `DB ${mb(sample.dbBytes)} WAL ${mb(sample.walBytes)} 警報 ${mb(sample.alarmBytes)}`,
          `空き ${mb(sample.freeDisk)}`,
          `メモリ ${mb(sample.app?.workingSet)} handle=${sample.app?.handles ?? "?"}`,
          top
            ? `上限に最も近いもの ${top.name} ${(top.ratio * 100).toFixed(1)}%`
            : "使用量 ?",
        ].join(" / "),
      );
      for (const [key, text] of Object.entries(sample.errors ?? {}))
        log(`  読めなかったもの ${key}: ${text}`);
    }
    appendFileSync(join(out, "samples.jsonl"), JSON.stringify(sample) + "\n");
    return sample.at;
  }

  let ended = false;
  let wake = () => {};
  process.on("SIGINT", () => {
    ended = true;
    wake();
  });
  log(`開始: ${hours} 時間、data ${data}、結果 ${out}`);
  // From the first measurement, so that the last one is not a moment short.
  const begin = await take("full");
  const end = begin + hours * 60 * MINUTE;
  for (let minute = 1; !ended; minute++) {
    const next = Math.min(begin + minute * MINUTE, end);
    // A timer may fire a little early.
    for (let wait; !ended && (wait = next - Date.now()) > 0;)
      await new Promise((done) => {
        const timer = setTimeout(done, wait);
        wake = () => (clearTimeout(timer), done());
      });
    if (ended || next >= end) break;
    // Behind by more than a minute (the PC slept, or a long read): go on from
    // now instead of catching up.
    const late = Math.floor((Date.now() - next) / MINUTE);
    if (late > 0) {
      log(`  計測が ${late} 分遅れました（PCのスリープか、長い読取り）`);
      const hourly = Math.floor((minute + late) / 60) > Math.floor(minute / 60);
      minute += late;
      await take(hourly || minute % 60 === 0 ? "full" : "minute");
    } else await take(minute % 60 === 0 ? "full" : "minute");
  }
  await take("full");
  log(ended ? "途中で終えました（Ctrl+C）" : "予定の時間を終えました");
  print(out);
}

function print(out) {
  const lines = (name) =>
    existsSync(join(out, name))
      ? readFileSync(join(out, name), "utf8").split("\n").filter(Boolean)
      : [];
  const samples = lines("samples.jsonl").map((line) => JSON.parse(line));
  const checks = summarize(
    samples,
    lines("ALERT.txt").length,
    Number(options.hours),
  );
  for (const { name, ok, text } of checks)
    console.log(
      `${ok === null ? "確認" : ok ? "合格" : "不合格"}  ${name}: ${text}`,
    );
  if (!checks.find((c) => c.name === "運転条件")?.ok)
    console.log(
      "試し運転の結果です。C6 の運転条件を確かめられないので、受入には使えません。",
    );
  console.log("合否はオーナーが受入記録で判断します。停止・joinは含みません。");
}

try {
  if (command === "run") await measure();
  else if (command === "summary" && dir) print(resolve(dir));
  else
    throw Error("使い方: soak.mjs run [--hours 24] … | soak.mjs summary <dir>");
} catch (error) {
  console.error(message(error));
  process.exitCode = 1;
}
