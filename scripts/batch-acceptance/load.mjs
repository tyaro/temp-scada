// The ledger full: 10,000 batches of 256 values, of several Hubs, DB Commands
// and versions. How long the PLC and the database wait while the screens read
// the queue, and what happens at the limit.
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";

import { accept, delay, ok, same, until } from "./lib.mjs";

const LIMIT = 10_000;

await accept("load", 256, async (s) => {
  const off = () =>
    s.hub.api("PUT", "/api/db-command-acceptance", { enabled: false });
  const middle = (list) => list.toSorted((a, b) => a - b)[list.length >> 1];
  const waiting = async () =>
    (await s.queue()).lines.reduce(
      (sum, line) => sum + line.waiting + line.held,
      0,
    );
  /** `done` of ten requests, in milliseconds. */
  const tenAsks = async (from) => {
    const took = [];
    for (let lot = from; lot < from + 10; lot++) {
      const asked = await s.ask(lot);
      if (asked.answer !== "done") throw Error(`lot ${lot}: ${asked.answer}`);
      took.push(asked.took);
    }
    return took;
  };
  await s.insist(1);
  await s.recorded(1);
  await off();
  const few = await tenAsks(2);

  // Fills the ledger with copies of one that waits: as many as leave room for 12.
  await s.server.kill();
  const db = new DatabaseSync(join(s.profile, "automation.db"));
  const columns = (table) =>
    db
      .prepare(`select name from pragma_table_info('${table}')`)
      .all()
      .map((c) => c.name)
      .filter((c) => c !== "seq");
  const copy = (table, key, changed) => {
    const list = columns(table);
    const from = list
      .map((name) => (changed.includes(name) ? "?" : name))
      .join(", ");
    const statement = db.prepare(
      `insert into ${table}(${list.join(", ")}) select ${from} from ${table} where ${key} = ?`,
    );
    return (values, source) =>
      statement.run(
        ...list.filter((c) => changed.includes(c)).map((c) => values[c]),
        source,
      );
  };
  const source = db
    .prepare(
      "select run_id, hub_id, contract_version from batches where state = 'waiting' order by seq limit 1",
    )
    .get();
  const addRun = copy("runs", "id", [
    "id",
    "correlation_id",
    "triggered_at_ms",
  ]);
  const addBatch = copy("batches", "run_id", [
    "run_id",
    "hub_id",
    "command",
    "contract_version",
    "batch_id",
    "state",
  ]);
  const addId = copy("batch_ids", "run_id", ["run_id", "hub_id", "batch_id"]);
  const other = [randomUUID(), randomUUID()];
  // 300 to be sent now; the others of 2 more Hubs, 3 Commands and 4 versions.
  const now = {
    hub_id: source.hub_id,
    command: "batch_log",
    contract_version: source.contract_version,
  };
  const kinds = [now];
  for (const hub_id of [source.hub_id, ...other])
    for (const command of ["batch_log", "b", "c"])
      for (const v of ["1", "2", "3", "4"])
        kinds.push({ hub_id, command, contract_version: v.repeat(64) });
  const room = 12;
  const hourAgo = Date.now() - 3_600_000;
  const fill =
    LIMIT -
    room -
    db
      .prepare(
        "select count(*) n from batches where state in ('waiting', 'held')",
      )
      .get().n;
  db.exec("begin");
  for (let i = 0; i < fill; i++) {
    const run_id = randomUUID();
    const kind = i < 300 ? now : kinds[1 + (i % (kinds.length - 1))];
    const batch_id = String(1_000_000 + i);
    // Not of the last minute, which has a limit of its own.
    addRun(
      { id: run_id, correlation_id: run_id, triggered_at_ms: hourAgo + i },
      source.run_id,
    );
    addBatch(
      {
        run_id,
        ...kind,
        batch_id,
        state: kind !== now && i % 10 === 0 ? "held" : "waiting",
      },
      source.run_id,
    );
    addId({ run_id, hub_id: kind.hub_id, batch_id }, source.run_id);
  }
  db.exec("commit");
  db.close();
  await s.serverAgain();
  const full = await s.queue();
  ok(
    "複数の Hub・DB Command・版で 9,988 件を積む",
    (await waiting()) === LIMIT - room,
    { lines: full.lines.length },
  );

  const many = await tenAsks(21);
  const looks = Promise.all(
    [0, 1, 2].map(() => s.server.do("look", { times: 15, everyMs: 1000 })),
  );
  const watched = await tenAsks(31).catch((error) => error.message);
  const look = (await looks).flat();
  const numbers = {
    few: middle(few),
    many: middle(many),
    watched,
    look: [middle(look) / 1000, Math.max(...look) / 1000],
  };
  ok(
    "画面 3 つが 1 秒ごとに読んでいても、読取りは 1 回 200 ms まで",
    Math.max(...look) < 200_000,
    numbers.look,
  );
  ok(
    "満杯に近くても、PLC への done の遅れは 300 ms まで",
    Math.max(...many) < Math.max(...few) + 300,
    { few, many },
  );
  // The 11th and 12th of what was left are in, the 13th is not.
  ok(
    "最後の 1 件まで受け、次の新しい番号は errorCode 7",
    watched === "lot 33: ng 7" && (await waiting()) === LIMIT,
    [watched, await waiting()],
  );
  await until("the PLC ready", () => !s.plc.bit(102));
  const again = await s.ask(32);
  ok(
    "満杯でも、控えてある番号の要求し直しには done を返し、枠を増やさない",
    again.answer === "done" && (await waiting()) === LIMIT,
    again,
  );

  // The database takes them again.
  const started = s.relay.answers.length;
  await s.hub.accept();
  const from = Date.now();
  await until("the first sent", () => s.relay.answers.length > started, 70_000);
  const sent = async (ms) => {
    const [count, at] = [s.relay.answers.length, Date.now()];
    await delay(ms);
    return Math.round(
      ((s.relay.answers.length - count) * 1000) / (Date.now() - at),
    );
  };
  const plain = await sent(5000);
  const reading = Promise.all(
    [0, 1, 2].map(() => s.server.do("look", { times: 5, everyMs: 1000 })),
  );
  const withScreens = await sent(5000);
  await reading;
  const sending = [];
  for (let lot = 41; lot < 46; lot++) sending.push((await s.ask(lot)).took);
  ok(
    "送信は 1 秒 10 件より速く、画面が読んでいても半分より落ちない",
    plain > 10 && withScreens > plain / 2,
    { plain, withScreens, "送信中の done": sending },
  );
  await until(
    "the line empty",
    async () =>
      (await s.queue()).lines.every(
        (l) => l.contractVersion !== source.contract_version,
      ),
    200_000,
  );
  const own = [
    ...Array.from({ length: 11 }, (_, i) => i + 1),
    ...Array.from({ length: 12 }, (_, i) => i + 21),
    41,
    42,
    43,
    44,
    45,
  ];
  ok(
    "今の版の全部が古い順に入り、PLC から控えた分の値も合う",
    same(s.wrong(own), []) && s.lots().length === 300 + own.length,
    { rows: s.lots().length, seconds: Math.round((Date.now() - from) / 1000) },
  );
  ok(
    "ほかの Hub・DB Command・版の控えは、送らずに残る",
    (await waiting()) === fill - 300,
    await waiting(),
  );
});
