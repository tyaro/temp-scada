// A file that takes more than 5 minutes: how long the Hub remembers a place
// in a list, which is counted from when each page was given. About 7 minutes.
import { mkdirSync, readdirSync } from "node:fs";
import { join } from "node:path";

import { accept, ok, same } from "./lib.mjs";
import { parse, wide } from "./wide.mjs";

await accept("slow", 3, async (s) => {
  const query = await wide(s, 6000, 100);
  mkdirSync(join(s.dir, "csv"));
  const path = join(s.dir, "csv/slow.csv");
  s.relay.slowRowsMs = 6000;
  const from = Date.now();
  const done = s.server.do("export", { query, path });
  // The screens go on meanwhile.
  const look = await s.server.do("look", { times: 50, everyMs: 1000 });
  ok(
    "書き出しの間も、画面の読取りは返る",
    Math.max(...look) < 200_000,
    `最長 ${Math.max(...look) / 1000} ms`,
  );
  ok(
    "書き出しの間も、バッチは記録される",
    (await s.insist(1)) === 1 && Boolean(await s.recorded(1)),
  );
  const { rows } = await done;
  const took = Math.round((Date.now() - from) / 1000);
  const lots = parse(path)
    .rows.slice(1)
    .map((row) => Number(row[1]));
  ok(
    "5 分を超える書き出しが、全部の行で完成する",
    took > 300 &&
      rows === 6000 &&
      same(
        lots,
        lots.map((_, i) => i + 1),
      ),
    { took, rows },
  );
  ok("一時ファイルが残らない", readdirSync(join(s.dir, "csv")).length === 1);
});
