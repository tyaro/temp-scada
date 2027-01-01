// The ledger is put back from a copy: of an earlier start, of the same start
// with and without the marker, and the whole PC.
import { cpSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { accept, delay, ok, same, until } from "./lib.mjs";

await accept("restore", 20, async (s) => {
  const copy = (from, to) => {
    rmSync(to, { recursive: true, force: true });
    cpSync(from, to, { recursive: true });
  };
  const at = (name) => join(s.dir, name);
  const mark = () => writeFileSync(join(s.profile, "automation.restore"), "");
  const sending = () =>
    until("compared", async () => {
      const now = await s.server.do("sending");
      return now.kind !== "notCompared" && now.kind !== "not_compared" && now;
    });
  const resume = async () =>
    s.server.do("resume", { stop: (await sending()).stop.id });
  const off = () =>
    s.hub.api("PUT", "/api/db-command-acceptance", { enabled: false });
  const held = async () =>
    (await s.server.do("queued")).held.map(({ batch }) => [
      batch.batchId,
      batch.reason,
    ]);
  await s.insist(1);
  await s.recorded(1);

  // Of an earlier start, without the marker.
  await off();
  await s.asked(2, 3);
  await s.server.kill();
  copy(s.profile, at("copy1"));
  await s.serverAgain();
  await s.hub.accept();
  await until("2 and 3 recorded", () => same(s.lots(), [1, 2, 3]), 80_000);
  await s.insist(4);
  await s.recorded(4);
  await s.server.kill();
  copy(at("copy1"), s.profile);
  await s.serverAgain();
  let now = await sending();
  ok(
    "前の起動の控えを戻すと、印が無くても送信が止まる",
    now.kind === "stopped",
    now,
  );
  ok("止まっている間も done を返す", (await s.asked(5)) === true);
  await delay(7000);
  ok("再開するまで送らない", same(s.lots(), [1, 2, 3, 4]));
  const answers = s.relay.answers.length;
  await resume();
  await s.recorded(5);
  const matched = s.relay.answers
    .slice(answers)
    .map((a) => a.content ?? a.outcome);
  ok(
    "再開すると、送った後だった 2 件は match で済みになり、新しい 1 件が入る",
    same(matched, ["match", "match", "success"]) &&
      same(s.lots(), [1, 2, 3, 4, 5]),
    matched,
  );
  const again = await s.ask(4);
  await delay(1500);
  ok(
    "控えが知らない番号の要求し直しは、done の後に保留（合図の時刻が違う）。行は増えない",
    again.answer === "done" &&
      same(await held(), [[4, "batch_duplicate_differs"]]) &&
      s.lots().length === 5,
    [again.answer, await held()],
  );

  // Of the same start: with the marker, and with it forgotten.
  for (const marked of [true, false]) {
    const lot = marked ? 11 : 21;
    await off();
    await s.asked(lot);
    await s.server.kill();
    await s.serverAgain();
    await sending();
    // The ledger as it is now, which no later start has changed.
    await s.server.kill();
    copy(s.profile, at("copy2"));
    copy(at("copy2"), s.profile);
    if (marked) mark();
    await s.serverAgain();
    now = await sending();
    await s.hub.accept();
    if (marked) {
      ok(
        "同じ起動の中の控えでも、印を置けば止まる",
        now.kind === "stopped",
        now,
      );
      await delay(6000);
      ok("印のある間は送らない", !s.lots().includes(lot));
      await resume();
    } else {
      ok(
        "同じ起動の中の控えは、印を忘れると止まらない（設計どおり）",
        now.kind === "allowed",
        now,
      );
    }
    await s.recorded(lot, 80_000);
    ok(
      `${marked ? "印あり" : "印なし"}: 1 行で値が合う`,
      same(s.wrong([lot]), []),
    );
  }

  // The whole PC: everything but the PLC.
  const parts = ["server", "hub", "pg", "numbers.json"];
  const stopAll = async () => {
    await s.server.kill();
    await s.hub.stop();
    await s.pg.stop();
  };
  const startAll = async () => {
    await s.pg.start();
    await s.hub.start();
  };
  await off();
  await s.asked(31);
  await stopAll();
  for (const part of parts) copy(at(part), at(`pc-${part}`));
  await startAll();
  await s.hub.accept();
  await s.serverAgain();
  await s.recorded(31, 80_000);
  await s.insist(32);
  await s.recorded(32);
  await stopAll();
  for (const part of parts) copy(at(`pc-${part}`), at(part));
  mark();
  await startAll();
  await s.serverAgain();
  now = await sending();
  ok("PC を丸ごと戻しても、印を置けば止まる", now.kind === "stopped", now);
  ok(
    "控えの後に記録した分は、DB からも消えている",
    !s.lots().includes(31) && !s.lots().includes(32),
    s.lots(),
  );
  ok(
    "Hub の受付も控えの時点（止めた状態）へ戻る",
    !(await s.hub.acceptance()).enabled,
  );
  await s.hub.accept();
  await resume();
  await s.recorded(31, 80_000);
  ok("再開すると、控えにあった 1 件は入る", same(s.wrong([31]), []));
  ok(
    "失った番号は、PLC が要求し直せば入る",
    (await s.insist(32)) >= 1 &&
      Boolean(await s.recorded(32)) &&
      same(s.wrong([32]), []),
  );
});
