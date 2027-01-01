// Writes to the PLC that arrive late, after those written since (S10b E4). The
// PLC compares `doneId` with its own number, as the signal sheet says: it never
// takes a batch for done that SCADA does not have, and nobody has to help.
import { DONE, DONE_ID, ERR, NG, REQ } from "./plc.mjs";
import { accept, delay, ok, same } from "./lib.mjs";

await accept(
  "late",
  3,
  async (s) => {
    const { plc } = s;
    const NONE = 4000;
    const bit = (address, on) => (device, at, value) =>
      device === "M" && at === address && value === on;
    const word = (address) => (device, at) => device === "D" && at === address;
    /**
     * At the moment `done` is written on, what was held back arrives. What the
     * PLC had then, what arrived, and what it had after that.
     */
    const overDone = () => {
      const seen = {};
      const now = () => ({
        doneId: plc.long(DONE_ID),
        done: plc.bit(DONE),
        ng: plc.bit(NG),
      });
      plc.onWrite = (address, on) => {
        if (address !== DONE || !on) return false;
        plc.onWrite = null;
        seen.before = now();
        seen.arrived = plc.late().map(({ writes }) => writes);
        seen.after = now();
        return false;
      };
      return seen;
    };
    /** The answer to `lot` was there, and just the one old write came over it. */
    const landed = (seen, lot, write, after) =>
      same(seen.before, { doneId: lot, done: true, ng: false }) &&
      same(seen.arrived, [write]) &&
      same(seen.after, { ...seen.before, ...after });
    const ID = (lot) => [
      ["D", DONE_ID, lot],
      ["D", DONE_ID + 1, 0],
    ];
    /** Just this write is held back: it was sent, and did not arrive. */
    const held = (write) =>
      same(
        plc.kept.map(({ writes }) => writes),
        [write],
      );
    const arrived = (what, write) =>
      ok(
        `（${what}が 1 つ、後から届いた）`,
        same(
          plc.late().map(({ writes }) => writes),
          [write],
        ),
      );
    const once = async (...lots) => {
      for (const lot of lots) await s.recorded(lot, 60_000);
      return same(s.wrong(lots), []);
    };
    await s.insist(1);

    // `done` of 2 arrives when 3 is asked for, and SCADA is not there at all.
    plc.holdBack(bit(DONE, true));
    ok(
      "done が届かなければ、応答は無い",
      (await s.ask(2, NONE)).answer === "none" && held([["M", DONE, true]]),
    );
    await s.insist(2);
    await s.free();
    await s.server.kill();
    plc.raise(3, s.values(3));
    arrived("2 の done＝1", [["M", DONE, true]]);
    ok(
      "番号を見ない PLC なら、控えていない 3 を済みと読む（遅れを再現できている）",
      plc.bit(DONE) && !plc.bit(NG) && !s.lots().includes(3),
    );
    ok(
      "番号を比べる PLC は、3 を済みにしない",
      (await plc.answer(NONE)) === "none" && plc.stale === 1,
      { doneId: plc.long(DONE_ID) },
    );
    plc.bits.set(REQ, false);
    await s.serverAgain();
    await plc.clear();
    await s.insist(3);
    ok("SCADA が戻ると、3 も 1 行", await once(2, 3));

    // The same while SCADA runs: it has the batch when the PLC reads `done`.
    plc.holdBack(bit(DONE, true));
    await s.ask(4, NONE);
    await s.insist(4);
    await s.free();
    plc.raise(5, s.values(5));
    arrived("4 の done＝1", [["M", DONE, true]]);
    const answer = await plc.answer(20_000);
    const had = await s.batch(5);
    ok(
      "SCADA が動いている間でも、済みと読んだときには控えてある",
      answer === "done" && had !== null,
      { answer, stale: plc.stale },
    );
    await plc.clear();
    ok("4 と 5 が 1 行ずつ", await once(4, 5));

    // `doneId` that does not arrive, and then does over that of the next.
    const told = plc.times(DONE);
    plc.holdBack(word(DONE_ID));
    const without = await s.ask(6, NONE);
    ok(
      "doneId が受理されなければ、done を書かない",
      without.answer === "none" && plc.times(DONE) === told && held(ID(6)),
    );
    await s.insist(6);
    await s.free();
    // Without an answer to 7 the PLC sees the same, and it must not count.
    await s.server.kill();
    const nothing = overDone();
    const silent = await s.ask(7, NONE);
    plc.onWrite = null;
    ok(
      "（応答そのものが無いときは、上書きを確かめたことにならない）",
      silent.answer === "none" &&
        plc.long(DONE_ID) === 6 &&
        !landed(nothing, 7, ID(6), { doneId: 6 }) &&
        held(ID(6)),
      nothing,
    );
    await s.serverAgain();
    const id = overDone();
    const over = await s.ask(7, NONE);
    ok(
      "7 の done が立った瞬間に古い doneId が上書きすると、7 を済みにしない",
      over.answer === "none" && landed(id, 7, ID(6), { doneId: 6 }),
      { answer: over.answer, ...id },
    );
    await s.insist(7);
    ok("要求し直して 7 も 1 行", await once(6, 7));

    // `ng` and its errorCode of the one before, when this one is there already.
    plc.holdBack(bit(NG, true));
    await plc.ask(7, s.values(8), NONE);
    await s.free();
    const ng = overDone();
    const old = await s.ask(8);
    ok(
      "前の ng が、控えた後の 8 に届く: PLC は失敗と読むが、SCADA は控えてある",
      old.answer === "ng 6" &&
        landed(ng, 8, [["M", NG, true]], { ng: true }) &&
        (await s.batch(8)) !== null,
      { ...old, ...ng },
    );
    ok(
      "立てていない ng も SCADA が落とし、同じ番号・同じ値の要求し直しで done",
      old.cleared && (await s.ask(8)).answer === "done" && (await once(8)),
    );
    plc.holdBack(word(ERR));
    const failed = plc.times(NG);
    await plc.ask(8, s.values(9), NONE);
    ok(
      "errorCode が受理されなければ、ng を書かない",
      plc.times(NG) === failed && held([["D", ERR, 6]]),
    );
    await s.free();
    plc.raise(9, s.values(9));
    arrived("前の errorCode", [["D", ERR, 6]]);
    ok(
      "古い errorCode だけが届いても、9 は done",
      (await plc.answer(20_000)) === "done",
    );
    await plc.clear();
    ok("9 も 1 行", await once(9));

    // `done` off of 10 arrives when 11 is told.
    plc.holdBack(bit(DONE, false));
    await s.ask(10);
    await s.free();
    const off = overDone();
    const gone = await s.ask(11, NONE);
    ok(
      "11 の done が立った瞬間に古い 0 が届いて消すと、応答は無い",
      gone.answer === "none" &&
        landed(off, 11, [["M", DONE, false]], { done: false }),
      { answer: gone.answer, ...off },
    );
    await s.insist(11);
    ok("要求し直して 11 も 1 行", await once(10, 11));

    // A late one with no request: SCADA takes it off by itself.
    let lot = 12;
    for (const [what, address, other] of [
      ["done", DONE, false],
      ["ng", NG, true],
    ]) {
      plc.holdBack(bit(address, true));
      if (other) await plc.ask(lot - 1, s.values(lot), NONE);
      else await s.ask(lot, NONE);
      if (!other) await s.insist(lot);
      await s.free();
      const from = Date.now();
      arrived(`${what}＝1`, [["M", address, true]]);
      await plc.clear(90_000);
      ok(
        `要求の無いときに届いた ${what}＝1 を、人の操作なしに落とす`,
        true,
        `${Date.now() - from} ms`,
      );
      lot++;
    }
    ok(
      "次のバッチもそのまま入る",
      (await s.asked(13)) === true && (await once(12, 13)),
    );

    // The server ends between `doneId` and `done`; the PLC goes on to 21.
    const before = plc.times(DONE);
    let killed;
    plc.onId = () => {
      plc.onId = null;
      killed = s.server.kill();
      return true;
    };
    plc.raise(20, s.values(20));
    const cut = await plc.answer(NONE);
    await killed;
    ok(
      "doneId の後に server が落ちると、done は届かない",
      cut === "none" && plc.long(DONE_ID) === 20 && plc.times(DONE) === before,
    );
    plc.bits.set(REQ, false);
    await delay(300);
    plc.raise(21, s.values(21));
    await s.serverAgain();
    const next = await plc.answer(NONE);
    ok(
      "次の起動の server は、控えていない 21 の番号を返さない",
      next === "none" || (await s.batch(21)) !== null,
      { next, doneId: plc.long(DONE_ID) },
    );
    await plc.clear();
    await s.insist(21);
    await s.insist(20);
    ok("20 と 21 が 1 行ずつ", await once(20, 21));

    const { openExecutions, stopped } = await s.server.do("status");
    ok(
      "最後に、途中の実行も、止まった処理も、保留も残らない",
      openExecutions.length === 0 &&
        stopped.length === 0 &&
        (await s.queue()).lines.every((line) => !line.held),
    );
  },
  { doneId: true },
);
