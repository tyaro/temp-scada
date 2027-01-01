// Answers that are lost: between the Hub and the server, and between
// PostgreSQL and the Hub. Nothing is lost, nothing is there twice, and the PLC
// is told once.
import { DONE } from "./plc.mjs";
import { accept, delay, ok, same, until } from "./lib.mjs";

await accept("answers", 20, async (s) => {
  const held = async () =>
    (await s.server.do("queued")).held.map(({ batch }) => [
      batch.batchId,
      batch.reason,
    ]);
  const other = (lot) => {
    const values = s.names.map(() => 7).join(", ");
    s.pg
      .sql(`insert into p.batch(record_name, batch_id, triggered_at, ${s.names.join(", ")})
      values ('line1', ${lot}, now(), ${values})`);
  };

  s.relay.lose = 1;
  ok("COMMIT の後に応答を失っても done", (await s.asked(1, 2)) === true);
  let shown = await s.recorded(1);
  ok(
    "送り直しが match で記録済みになる",
    same(
      s.relay.answers.slice(0, 2).map((a) => [a.outcome, a.content]),
      [
        ["success", undefined],
        ["duplicate", "match"],
      ],
    ),
    s.relay.answers.slice(0, 2),
  );
  await s.recorded(2);
  ok(
    "後ろのバッチも入り、どれも 1 行",
    same(s.wrong([1, 2]), []) && same(s.lots(), [1, 2]),
    s.lots(),
  );
  const [one, two] = s.relay.sent;
  ok(
    "送り直しは相関 ID だけが違う",
    one.correlationId !== two.correlationId &&
      same({ ...one, correlationId: 0 }, { ...two, correlationId: 0 }),
  );

  other(3);
  ok("先に違う値の行があっても done", (await s.asked(3, 4)) === true);
  await s.recorded(4);
  ok(
    "違う値との重複は保留、後ろは進む",
    same(await held(), [[3, "batch_duplicate_differs"]]),
    await held(),
  );

  other(5);
  s.relay.lose = 1;
  const from = s.relay.answers.length;
  await s.asked(5, 6);
  await s.recorded(6);
  ok(
    "違う値との重複の答えを失っても、済みにせず保留",
    (await held()).length === 2 &&
      s.relay.answers
        .slice(from, from + 2)
        .every((a) => a.content === "mismatch"),
    await held(),
  );
  ok(
    "保留の 2 件の DB の行は、先の値のまま",
    same(s.wrong([3, 4, 5, 6]), [3, 5]),
  );

  s.pgRelay.loseCommits = 1;
  const lostAt = s.relay.answers.length;
  ok(
    "PostgreSQL の COMMIT の答えを失っても done",
    (await s.asked(7, 8)) === true,
  );
  await s.recorded(8, 60_000);
  const through = s.relay.answers.slice(lostAt);
  ok(
    "Hub は結果不明と答え、送り直しで決まる",
    through[0].outcome === "unknown" && s.pgRelay.lost === 1,
    through.map((a) => [a.status, a.outcome, a.code, a.content]),
  );
  ok("どちらも 1 行で値が合う", same(s.wrong([7, 8]), []));
  const control = await s.hub.acceptance();
  ok(
    "無人の送り直しを認めた定義の結果不明では、受付が止まらない",
    control.enabled ?? control.accepting,
    { ...control, recent: undefined, slots: undefined, retention: undefined },
  );

  // The server ends while the Hub's answer is on its way.
  s.relay.hold = true;
  await s.asked(9);
  await until(
    "the Hub answered",
    () =>
      s.relay.answers.at(-1)?.correlationId ===
        s.relay.sent.at(-1).correlationId && s.lots().includes(9),
  );
  await s.server.kill();
  s.relay.hold = false;
  const done = s.plc.times(DONE);
  await s.serverAgain();
  const before = Date.now();
  await s.recorded(9);
  ok(
    "答えの前に server を落としても、次の起動で match になり記録済み",
    s.relay.answers.at(-1).content === "match" && same(s.wrong([9]), []),
    `${Date.now() - before} ms`,
  );
  await delay(1500);
  ok(
    "送り直しても PLC へ done をもう一度返さない",
    s.plc.times(DONE) === done,
    [done, s.plc.times(DONE)],
  );

  // A user decides about one that is held.
  const [row] = (await s.server.do("queued")).held;
  s.pg.sql("delete from p.batch where batch_id = 3");
  await s.server.do("resend", {
    run: row.batch.runId,
    confirmed: { changes: row.batch.changes, contractVersion: row.resendTo },
  });
  shown = await s.recorded(3);
  ok("違う行を消してから、もう一度送ると入る", same(s.wrong([3]), []));
  const [last] = (await s.server.do("queued")).held;
  await s.server.do("drop", {
    run: last.batch.runId,
    changes: last.batch.changes,
  });
  ok("送るのをやめると、保留が無くなる", same(await held(), []));
});
