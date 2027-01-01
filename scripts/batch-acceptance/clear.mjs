// The Hub, or the PLC's line, ends at the very moment an answer is written to
// the PLC: `done` on, and `done` off.
import { DONE } from "./plc.mjs";
import { accept, delay, ok, same } from "./lib.mjs";

await accept("clear", 3, async (s) => {
  await s.insist(1);
  const open = async () =>
    (await s.server.do("status")).openExecutions.map((e) => [
      e.state,
      e.reason,
    ]);
  /** Ends the Hub when the SCADA has written `on` to `done`, or holds the PLC's answers. */
  const when = (on, then) => {
    s.plc.onWrite = (address, value) => {
      if (address !== DONE || value !== on) return false;
      s.plc.onWrite = null;
      then();
      return true;
    };
  };
  const hang = () => {
    s.plc.hang = true;
    setTimeout(() => (s.plc.hang = false), 15_000);
  };
  // The line is cut, and no connection is taken for 40 s.
  const gone = () => {
    s.plc.cut();
    setTimeout(() => (s.plc.gone = false), 40_000);
  };
  const die = () => void s.hub.kill().then(() => s.hub.start());
  let lot = 1;
  for (const [what, then] of [
    ["Hub が落ちる", die],
    ["PLC の応答が 15 秒途切れる", hang],
    ["PLC との接続が 40 秒切れる", gone],
  ]) {
    for (const on of [true, false]) {
      lot++;
      when(on, then);
      const from = Date.now();
      s.plc.raise(lot, s.values(lot));
      let answer = await s.plc.answer(4000);
      s.plc.bits.set(100, false);
      let after = [];
      const free = () => !s.plc.bit(DONE) && !s.plc.bit(102);
      // Both off, and no execution left: what the next request waits for.
      for (
        const end = Date.now() + 90_000;
        Date.now() < end;
        await delay(250)
      ) {
        after = await open().catch(() => ["?"]);
        if (free() && after.length === 0) break;
      }
      const name = `done を ${on ? 1 : 0} にした瞬間に${what}`;
      ok(
        `${name}: 人の操作なしに次の要求を待つ状態へ戻る`,
        free() && after.length === 0,
        { answer, ms: Date.now() - from, after },
      );
      for (const e of (await s.server.do("status")).openExecutions) {
        await s.server.do("clean", { request: e.tags.request, run: e.runId });
      }
      await s.insist(lot);
      await s.recorded(lot, 60_000);
      ok(`${name}: 同じ番号で要求し直して 1 行`, same(s.wrong([lot]), []));
    }
  }
});
