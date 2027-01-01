// A PLC that goes on asking while the server, the Hub, PostgreSQL and the
// connections between them end at any moment. What was told `done` is in the
// database once, as it was. `BATCH_CHAOS_SECONDS` for a longer run. With
// `BATCH_DONE_ID=1`, writes to the PLC arrive late too, out of their order.
import { accept, delay, ok, same, until } from "./lib.mjs";

const SECONDS = Number(process.env.BATCH_CHAOS_SECONDS ?? 60);

await accept("chaos", 20, async (s) => {
  await s.insist(1);
  const lots = [1];
  let going = true;
  let last = false;
  const tries = [];
  const plc = (async () => {
    while (!last) {
      const lot = lots.length + 1;
      tries.push(await s.insist(lot));
      lots.push(lot);
    }
  })();
  // The user of the screens, for an answer that could not be taken off.
  let byHand = 0;
  const user = (async () => {
    while (going) {
      await delay(2000);
      const status = await Promise.race([
        s.server.do("status").catch(() => null),
        delay(1000),
      ]);
      for (const open of status?.openExecutions ?? []) {
        if (open.state !== "clear_failed") continue;
        const clean = { request: open.tags.request, run: open.runId };
        if (
          await s.server.do("clean", clean).then(
            () => true,
            () => false,
          )
        )
          byHand++;
      }
    }
  })();
  const broken = {};
  let arrived = 0;
  const breaks = {
    // At any moment of a request: every one takes about a second.
    server: async () => {
      await s.server.kill();
      await s.startServer();
    },
    hub: async () => {
      await s.hub.kill();
      await s.hub.start();
    },
    db: async () => {
      await s.pg.kill();
      await delay(Math.random() * 1500);
      await s.pg.start();
    },
    answer: async () => void s.relay.lose++,
    commit: async () => void s.pgRelay.loseCommits++,
    cut: async () => s.pgRelay.cut(),
    // The next write of an answer, whichever: 3 to 30 s late.
    late: async () => {
      s.plc.holdBack(() => true);
      setTimeout(
        () => (arrived += s.plc.late()),
        3000 + Math.random() * 27_000,
      );
    },
  };
  const kinds = [
    "server",
    "server",
    "server",
    "hub",
    "db",
    "answer",
    "answer",
    "commit",
    "cut",
    ...(s.doneId ? ["late", "late", "late", "late"] : []),
  ];
  for (
    const end = Date.now() + SECONDS * 1000;
    Date.now() < end;
    await delay(500 + Math.random() * 2500)
  ) {
    const kind = kinds[Math.floor(Math.random() * kinds.length)];
    broken[kind] = (broken[kind] ?? 0) + 1;
    await breaks[kind]();
  }
  s.relay.lose = 0;
  s.pgRelay.loseCommits = 0;
  s.plc.holdBack(null);
  arrived += s.plc.late();
  last = true;
  await plc;
  going = false;
  await user;
  ok(
    `${SECONDS} 秒の間、どこを落としても、PLC は done まで進む`,
    lots.length > 5,
    { lots: lots.length, broken, arrived, stale: s.plc.stale, tries },
  );
  const empty = async () =>
    (await s.queue().catch(() => null))?.lines.every((l) => !l.waiting);
  await until("nothing waits", empty, 180_000);
  const { lines } = await s.queue();
  ok("後始末のやり直しに、人の操作が要らない", byHand === 0, byHand);
  ok(
    "全部片付き、保留も残らない",
    lines.every((l) => !l.held),
    lines,
  );
  ok(
    "done を返した全部のバッチが、値もそのままで 1 行ずつある",
    same(s.wrong(lots), []),
    s.wrong(lots),
  );
  ok("ほかの行は無い", s.lots().length === lots.length, s.lots().length);
  const { openExecutions, stopped } = await s.server.do("status");
  ok(
    "途中の実行も、止まった処理も残らない",
    openExecutions.length === 0 && stopped.length === 0,
  );
});
