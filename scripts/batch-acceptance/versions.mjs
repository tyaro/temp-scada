// The DB Command is changed: another table, made anew under its name, and a
// table whose rows were moved. What was kept for the version before is never
// sent by itself.
import { accept, delay, ok, same, until } from "./lib.mjs";

await accept("versions", 20, async (s) => {
  const off = () =>
    s.hub.api("PUT", "/api/db-command-acceptance", { enabled: false });
  const lines = async () =>
    (await s.queue()).lines.map((l) => ({
      version: l.contractVersion.slice(0, 6),
      applied: l.appliedVersion?.slice(0, 6),
      waiting: l.waiting,
      neverSent: l.neverSent,
      held: l.held,
      stopped: l.stopped,
    }));
  const count = async (name) =>
    (await lines()).reduce((sum, line) => sum + line[name], 0);
  const move = async (from) => {
    const { applied } = await s.server.do("status");
    const same = {
      hubId: applied.hubId,
      revision: applied.revision,
      command: "batch_log",
      from,
      to: s.log.contractVersion,
    };
    return s.server.do("move", { same });
  };
  await s.insist(1);
  await s.recorded(1);

  // Another table.
  await off();
  await s.asked(2, 3);
  s.createTable("batch2");
  const first = s.log.contractVersion;
  s.log = await s.hub.change(s.log, s.command("batch2"));
  ok("別の表へ変えると、版が変わる", s.log.contractVersion !== first);
  await s.newKey();
  await s.hub.accept();
  await until(
    "the line stopped",
    async () => (await lines()).some((l) => l.stopped),
    40_000,
  );
  const refused = await s.ask(4);
  ok("適用し直すまで、新しい要求は errorCode 3", refused.answer === "ng 3", [
    refused,
    await lines(),
  ]);
  await s.apply();
  ok(
    "適用し直すと、次のバッチは新しい表へ入る",
    (await s.insist(4)) === 1 &&
      Boolean(await s.recorded(4)) &&
      same(s.lots("batch2"), [4]),
  );
  await s.server.kill();
  await s.serverAgain();
  await delay(7000);
  ok(
    "前の版の 2 件は、起動し直しても、どちらの表にも送らない",
    same(s.lots("batch2"), [4]) &&
      same(s.lots(), [1]) &&
      (await count("waiting")) === 2,
    await lines(),
  );
  const moved = await move(first);
  await until("both recorded", () => same(s.lots("batch2"), [4, 2, 3]));
  ok(
    "登録先を確かめて「新しい版で送る」と、新しい表へ順に入る",
    moved.moved === 2 && same(s.wrong([2, 3], "batch2"), []),
    moved,
  );

  // Made anew under the same name, while it is not known whether one is in.
  await s.recorded(3);
  s.relay.lose = 1;
  await s.ask(5);
  await until("the answer lost", () => s.relay.lose === 0);
  s.log = await s.hub.change(s.log, s.command("batch2"), true);
  await s.newKey();
  await s.apply();
  await delay(7000);
  const [held] = (await s.server.do("queued")).held;
  ok(
    "同じ名前で作り直すと、結果不明の 1 件は自動で送らず保留",
    held?.batch.batchId === 5 && (await count("held")) === 1,
    held?.batch,
  );
  await s.server.do("resend", {
    run: held.batch.runId,
    confirmed: { changes: held.batch.changes, contractVersion: held.resendTo },
  });
  await s.recorded(5);
  ok(
    "1 件ずつ送り直すと、match で済みになり 1 行",
    s.relay.answers.at(-1).content === "match" &&
      same(s.wrong([5], "batch2"), []),
  );

  // The rows are moved to another table.
  await off();
  await s.asked(6);
  const before = s.log.contractVersion;
  s.createTable("batch3");
  const names = ["record_name", "batch_id", "triggered_at", ...s.names].join(
    ", ",
  );
  s.pg.sql(
    `insert into p.batch3(${names}) select ${names} from p.batch2 order by seq`,
  );
  s.log = await s.hub.change(s.log, s.command("batch3"));
  await s.newKey();
  await s.hub.accept();
  await s.apply();
  await move(before);
  await s.recorded(6);
  await s.insist(7);
  await s.recorded(7);
  ok(
    "行を移した表へ変えても、二重にならず全部そろう",
    same(s.lots("batch3"), [4, 2, 3, 5, 6, 7]) &&
      same(s.wrong([2, 3, 4, 5, 6, 7], "batch3"), []),
    s.lots("batch3"),
  );
  // A request again from before the change.
  const again = await s.ask(2);
  ok(
    "前の版で記録した番号の要求にも done を返し、行は増えない",
    again.answer === "done" && s.lots("batch3").length === 6,
    again,
  );
});
