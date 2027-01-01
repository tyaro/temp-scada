// A batch goes in as it was; the database stops, and ends at once.
import { DONE, NG, VALUES } from "./plc.mjs";
import { accept, delay, ok, same, until } from "./lib.mjs";

await accept("record", 256, async (s) => {
  const first = await s.ask(1);
  ok(
    "要求に done を返し、落とすと done も落ちる（256 値）",
    first.answer === "done" && first.cleared,
    first,
  );
  const shown = await s.recorded(1);
  ok("DB の行が PLC の値と同じで 1 行", same(s.wrong([1]), []), s.lots());
  const at = s.pg.sql(
    "select (extract(epoch from triggered_at)*1000)::bigint from p.batch",
  );
  ok(
    "合図の時刻が台帳と DB で同じ",
    Number(at) === shown.run.triggeredAtMs,
    at,
  );
  const sent = s.relay.sent[0];
  ok(
    "Hub へ送った内容が台帳の控えと同じ",
    same(Object.values(sent.values).map(Number), s.values(1)) &&
      Number(sent.batchId) === 1,
    {
      batchId: sent.batchId,
      correlationId: sent.correlationId,
      shown: shown.batch.correlationId,
    },
  );
  ok(
    "done は 1 回だけ、ng は無し",
    s.plc.times(DONE) === 1 && s.plc.times(NG) === 0,
  );

  // The same request again, and its number with other values.
  const again = await s.ask(1);
  ok(
    "同じ番号・同じ値の要求には done を返し、控え直さない",
    again.answer === "done",
    again,
  );
  const other = await s.plc.ask(1, s.values(2));
  ok("同じ番号で違う値は errorCode 6", other.answer === "ng 6", other);
  ok(
    "どちらも DB へは送らない",
    s.relay.sent.length === 1 && same(s.lots(), [1]),
  );

  // 2. The database is stopped as it should be, 3. and all at once.
  for (const [how, lots] of [
    ["stop", [11, 12, 13]],
    ["kill", [21, 22, 23]],
  ]) {
    const what = how === "stop" ? "DB を止めている間" : "DB を強制終了した間";
    await s.pg[how]();
    const from = Date.now();
    ok(
      `${what}も done を返す`,
      (await s.asked(...lots)) === true,
      `${Date.now() - from} ms`,
    );
    const waiting = (await s.queue()).lines.reduce(
      (sum, line) => sum + line.waiting,
      0,
    );
    ok(`${what}の 3 件が待つ`, waiting === 3, (await s.queue()).lines);
    await s.pg.start();
    const back = Date.now();
    await until(
      "all recorded",
      () => lots.every((lot) => s.lots().includes(lot)),
      100_000,
    );
    ok(
      `${what}の分が、戻ると古い順に入る`,
      same(s.lots().slice(-3), lots),
      `${Date.now() - back} ms`,
    );
    ok(`${what}の分の値が合う`, same(s.wrong(lots), []));
  }
  await until("the queue empty", async () =>
    (await s.queue()).lines.every((l) => !l.waiting && !l.held),
  );
  ok(
    "done は要求の数だけ（1 と、同じ要求の 1、止めた間の 6）",
    s.plc.times(DONE) === 8,
    s.plc.times(DONE),
  );

  // How old the 256 values are when they are read: a counter in the PLC.
  const fresh = [];
  for (let lot = 31; lot < 41; lot++) {
    const values = s.values(lot);
    s.plc.raise(lot, values);
    const from = Date.now();
    await s.plc.answer(5000);
    fresh.push(Date.now() - from);
    await s.plc.clear();
    await delay(250);
  }
  await s.recorded(40);
  ok(
    "256 値の要求から done まで（10 回、ミリ秒）",
    Math.max(...fresh) < 3000,
    fresh,
  );
  s.plc.words.set(VALUES, 0);
});
