// The numbers of `doneId` themselves (S10b E4): across the two words, the tags
// of the Hub changed under it, and how much longer the PLC waits for `done`.
import { DONE, DONE_ID } from "./plc.mjs";
import { accept, ok, same } from "./lib.mjs";

await accept(
  "numbers",
  20,
  async (s) => {
    const { plc } = s;
    s.perMinute = 600;
    await s.apply();

    const lots = [1, 65_535, 65_536, 65_537, 131_071, 131_072];
    lots.push(16_777_216, 2_130_000_001, 2_147_483_647);
    ok("2 ワードの境をまたぐ番号も done", (await s.asked(...lots)) === true);
    ok(
      "Hub は、doneId の 2 ワードを必ず 1 つの命令で書く",
      plc.halves === 0,
      plc.halves,
    );
    for (const lot of lots) await s.recorded(lot);
    ok("どれも 1 行で値が合う", same(s.wrong(lots), []));
    const zero = await s.ask(0);
    ok(
      "番号 0 は errorCode 2。控えず、doneId も書かない",
      zero.answer === "ng 2" &&
        plc.long(DONE_ID) === lots.at(-1) &&
        !s.lots().includes(0),
      zero,
    );

    // The administrator changes the tags of the Hub while the server runs.
    const at = 906;
    await s.moveTag("doneid", `D${at}`);
    const moved = await s.ask(200);
    ok(
      "doneId の番地だけを変えると errorCode 3。前の番地にも新しい番地にも書かない",
      moved.answer === "ng 3" &&
        plc.long(at) === 0 &&
        plc.long(DONE_ID) === lots.at(-1),
      moved,
    );
    await s.apply();
    plc.idAt = at;
    ok("適用し直すと、新しい番地で done", (await s.asked(200)) === true);

    // As the sheet says: stopped, changed, applied, and on again.
    s.enabled = false;
    await s.apply();
    await s.free();
    await s.moveTag("doneid", `D${DONE_ID}`);
    ok(
      "止めた間の要求には、何も返さない",
      (await s.ask(201, 2500)).answer === "none",
    );
    s.enabled = true;
    await s.apply();
    plc.idAt = DONE_ID;
    ok("止めて、変えて、適用し直す手順で done", (await s.asked(201)) === true);

    const elsewhere = 110;
    await s.moveTag("done", `M${elsewhere}`);
    const told = plc.times(DONE);
    const done = await s.ask(202);
    ok(
      "done の番地を変えても errorCode 3。どちらの番地にも done を書かない",
      done.answer === "ng 3" &&
        plc.times(DONE) === told &&
        !plc.written.some(([address]) => address === elsewhere),
      done,
    );
    await s.moveTag("done", `M${DONE}`);
    ok("元の番地に戻すと done", (await s.asked(202)) === true);
    for (const lot of [200, 201, 202]) await s.recorded(lot);
    ok("変えた前後の 3 件も 1 行ずつ", same(s.wrong([200, 201, 202]), []));

    // In turns, so that the PC is the same for both.
    const took = { with: [], without: [] };
    let lot = 300;
    for (const doneId of [true, false, true, false]) {
      s.doneId = doneId;
      plc.compares = doneId;
      await s.free();
      await s.apply();
      for (let i = 0; i < 20; i++) {
        const asked = await s.ask(++lot);
        if (asked.answer !== "done") throw Error(`${lot}: ${asked.answer}`);
        took[doneId ? "with" : "without"].push(asked.took);
      }
    }
    const shown = Object.fromEntries(
      Object.entries(took).map(([name, list]) => {
        const sorted = list.toSorted((a, b) => a - b);
        return [name, { middle: sorted[20], max: sorted.at(-1) }];
      }),
    );
    ok(
      "done まで、どれも 3 秒以内（各 40 回、ミリ秒）",
      took.with.every((ms) => ms < 3000),
      shown,
    );
  },
  { doneId: true },
);
