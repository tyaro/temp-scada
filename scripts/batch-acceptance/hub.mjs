// The Hub ends, is held by its administrator, or refuses the key; the server
// ends with batches it has not sent.
import { DONE } from "./plc.mjs";
import { accept, delay, ok, same, until } from "./lib.mjs";

await accept("hub", 20, async (s) => {
  const enabled = async () => (await s.hub.acceptance()).enabled;
  const waiting = async () =>
    (await s.queue()).lines.reduce((sum, line) => sum + line.waiting, 0);
  const line = async () =>
    (await s.queue()).lines.map(({ waiting, held, stopped, firstReason }) => ({
      waiting,
      held,
      stopped,
      firstReason,
    }));
  await s.insist(1);
  await s.recorded(1);

  // The Hub is killed between the COMMIT and its answer.
  s.pgRelay.loseCommits = 1;
  const asked = await s.ask(2);
  await until("the COMMIT lost", () => s.pgRelay.lost === 1);
  await s.hub.kill();
  ok(
    "Hub を COMMIT の途中で強制終了しても、done は返し終えている",
    asked.answer === "done" && s.relay.answers.length === 1,
  );
  s.plc.raise(3, s.values(3));
  ok(
    "Hub が止まっている間の要求には、何も返さない",
    (await s.plc.answer(2500)) === "none",
  );
  await s.hub.start();
  const from = Date.now();
  const late = await s.plc.answer(20_000);
  ok("Hub が戻ると、立てたままの要求に done を返す", late === "done", [
    late,
    `${Date.now() - from} ms`,
  ]);
  await s.plc.clear();
  await s.recorded(3, 60_000);
  ok(
    "人の操作なしに受付が戻り、途中の 1 件も 1 行",
    (await enabled()) && same(s.wrong([1, 2, 3]), []),
    s.relay.answers
      .slice(1)
      .map((a) => [a.status, a.outcome, a.content ?? a.code]),
  );

  // The administrator holds the recording.
  await s.hub.api("PUT", "/api/db-command-acceptance", { enabled: false });
  ok(
    "管理者が受付を止めた間も done",
    (await s.asked(11, 12)) === true,
    await line(),
  );
  await s.hub.stop();
  await s.hub.start();
  await delay(3000);
  ok(
    "管理者が止めた受付は、Hub を起動し直しても戻らず、2 件は待つ",
    !(await enabled()) && (await waiting()) === 2,
    await line(),
  );

  // The server ends with them.
  const done = s.plc.times(DONE);
  await s.server.kill();
  await s.serverAgain();
  ok(
    "server を強制終了しても、待つ 2 件は残る",
    (await waiting()) === 2,
    await line(),
  );
  await s.hub.accept();
  await until(
    "both recorded",
    () => same(s.lots().slice(-2), [11, 12]),
    80_000,
  );
  ok("受付を戻すと、人の操作なしに古い順に入る", same(s.wrong([11, 12]), []));
  ok("その間に PLC へ done を返し直さない", s.plc.times(DONE) === done);

  // Another DB Command of the same Hub, which does not allow to send again.
  s.createTable("other");
  const manual = await s.hub.resource(
    "other_log",
    "command",
    s.command("other", { resend: undefined }),
  );
  await s.newKey(manual);
  const values = Object.fromEntries(s.names.map((name) => [name, 1]));
  s.pgRelay.loseCommits = 1;
  const other = await s.hub.ask(
    "POST",
    "/api/v1/db-commands/other_log/execute",
    {
      contractVersion: manual.contractVersion,
      correlationId: "o-1",
      recordName: "line1",
      batchId: 1,
      triggeredAt: "2027-01-01T00:00:00Z",
      values,
    },
    { Authorization: `Bearer ${s.dbKey}` },
  );
  ok(
    "無人の送り直しを認めない定義の結果不明で、受付全体が止まる",
    other.body.outcome === "unknown" && !(await enabled()),
    [other.status, other.body, await enabled()],
  );
  ok(
    "その間も done を返し、控える",
    (await s.asked(21, 22)) === true && (await waiting()) === 2,
    await line(),
  );
  const open = await until("the investigation", async () => {
    const { investigations } = await s.hub.acceptance();
    return investigations.length && investigations;
  });
  await s.hub.api(
    "POST",
    `/api/db-command-investigations/${open[0].id}/close`,
    {
      transactionsEnded: true,
      resolution: "unprovable",
      comparison: "unavailable",
      evidence: "none",
    },
  );
  await delay(6000);
  ok(
    "調査を閉じただけでは戻らない",
    !(await enabled()) && (await waiting()) === 2,
  );
  await s.hub.accept();
  await until(
    "both recorded",
    () => same(s.lots().slice(-2), [21, 22]),
    80_000,
  );
  ok("管理者が再開すると、溜まった分が順に入る", same(s.wrong([21, 22]), []));

  // The key is taken back.
  const keys = await s.hub.api("GET", "/api/db-keys");
  for (const key of keys) await s.hub.api("DELETE", `/api/db-keys/${key.id}`);
  ok("鍵を失効させた後も done", (await s.asked(31, 32)) === true);
  const stopped = await until(
    "the line stopped",
    async () => (await line()).find((l) => l.stopped),
    20_000,
  );
  ok("送信だけが止まり、理由が出る", stopped.waiting === 2, stopped);
  await s.newKey();
  await until(
    "both recorded",
    () => same(s.lots().slice(-2), [31, 32]),
    30_000,
  );
  ok("新しい鍵を登録すると、溜まった分が順に入る", same(s.wrong([31, 32]), []));
});
