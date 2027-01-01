// The list of what was recorded, and its CSV: 200 columns, rows that come
// while it is read, Japanese, and a file on a Windows share.
import {
  mkdirSync,
  readdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { spawn } from "node:child_process";
import { join } from "node:path";

import { accept, delay, ok, same } from "./lib.mjs";
import { add, expected, parse, wide, WIDTH } from "./wide.mjs";

await accept("list", 3, async (s) => {
  const query = await wide(s, 1500);
  const names = await s.server.do("datasets");
  ok("鍵で読める一覧の名前が出る", same(names.names, ["wide"]), names.names);

  // Every page, with rows that come before and after the place read.
  const seen = [];
  let [cursor, pages, slowest] = [null, 0, 0];
  do {
    const from = Date.now();
    const page = await s.server.do("page", { query, cursor });
    slowest = Math.max(slowest, Date.now() - from);
    seen.push(...page.rows.map((row) => Number(row[1])));
    cursor = page.next;
    if (++pages === 3) add(s, -5, 0);
    if (pages === 4) add(s, 1501, 1505);
  } while (cursor);
  const all = Array.from({ length: 1505 }, (_, i) => i + 1);
  ok(
    "読んでいる間に前後へ行が増えても、元の行は抜けず、2 度出ない。後ろの行は出る",
    same(seen, all),
    { pages, rows: seen.length, slowest: `${slowest} ms` },
  );
  const some = {
    ...query,
    filters: [{ column: "batch", op: "gte", value: "1500" }],
  };
  ok(
    "条件で絞る",
    same(
      (await s.server.do("page", { query: some, cursor: null })).rows.map(
        (row) => row[1],
      ),
      ["1500", "1501", "1502", "1503", "1504", "1505"],
    ),
  );

  // The file, 200 columns x 1,511 rows.
  const dir = join(s.dir, "csv");
  mkdirSync(dir);
  const write = (path, asked = query) =>
    s.server.do("export", { query: asked, path });
  const path = join(dir, "一覧.csv");
  const from = Date.now();
  const { rows } = await write(path);
  ok(`${WIDTH} 列 × 1,511 件を書き出す`, rows === 1511, {
    ms: Date.now() - from,
    bytes: statSync(path).size,
  });
  const csv = parse(path);
  const want = expected(s, -5, 1505);
  const got = csv.rows.slice(1);
  const time = (text) => text.replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "");
  const number = (text) => String(Number(text));
  const flag = { t: "true", f: "false", true: "true", false: "false" };
  const plain = (row) =>
    row.map((cell, i) =>
      cell === null
        ? null
        : i === 2
          ? time(cell)
          : i === 7 || i === 8
            ? number(cell)
            : i === 9
              ? flag[cell]
              : cell,
    );
  const differs = want.findIndex(
    (row, i) => !same(plain(row), plain(got[i] ?? [])),
  );
  const at =
    differs < 0
      ? null
      : plain(want[differs]).findIndex(
          (cell, i) => cell !== plain(got[differs])[i],
        );
  ok(
    "CSV の全部の値が DB と同じ（日本語・NULL・空・改行・引用符・桁の多い数・時刻）",
    csv.bom && csv.ended && got.length === want.length && differs < 0,
    differs < 0 ? got[0].slice(0, 11) : [want[differs][at], got[differs]?.[at]],
  );
  ok("一時ファイルが残らない", same(readdirSync(dir), ["一覧.csv"]));

  // A share of Windows: the file there is replaced, or stays as it was.
  const share = `\\\\localhost\\${s.dir.replace(":", "$").replaceAll("/", "\\")}\\csv\\共有.csv`;
  await write(share, some);
  const small = readFileSync(share).length;
  await write(share);
  ok(
    "共有フォルダー（SMB）のファイルを置き換える",
    readFileSync(share).equals(readFileSync(path)),
    { share: share.replace(/\$.*\\csv/, "$\\…\\csv"), small },
  );
  const before = readFileSync(share);
  writeFileSync(
    join(dir, "ro.ps1"),
    `param($path)\n$file = [IO.File]::Open($path, 'Open', 'Read', 'Read')\n'open'\n[Console]::In.ReadLine()\n$file.Close()\n`,
  );
  const holder = spawn(
    "powershell.exe",
    [
      "-NoProfile",
      "-ExecutionPolicy",
      "Bypass",
      "-File",
      join(dir, "ro.ps1"),
      share,
    ],
    { windowsHide: true },
  );
  await new Promise((done) => holder.stdout.once("data", done));
  const refused = await write(share, some).then(
    () => "written",
    (error) => error.message,
  );
  holder.stdin.write("\n");
  await new Promise((done) => holder.on("exit", done));
  ok(
    "Excel などが開いているファイルは置き換えられず、理由が返り、前の中身が残る",
    refused !== "written" && readFileSync(share).equals(before),
    refused,
  );
  await delay(100);
  ok(
    "断られた書き出しの一時ファイルも残らない",
    same(readdirSync(dir).sort(), ["ro.ps1", "一覧.csv", "共有.csv"].sort()),
    readdirSync(dir),
  );
});
