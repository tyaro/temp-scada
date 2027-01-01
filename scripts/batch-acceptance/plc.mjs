// A PLC as far as the Hub sees one: SLMP 4E binary over TCP, with the devices
// M and D, and the ladder that asks for a batch record. It lives in the script,
// so its signals stay when the Hub or the server is killed, and every answer
// written to it is counted.
import { createServer } from "node:net";
import { setTimeout as delay } from "node:timers/promises";

const M = 0x90;
const D = 0xa8;
const OK = 0;
const WRONG_COMMAND = 0xc059;

export const REQ = 100;
export const DONE = 101;
export const NG = 102;
export const ERR = 900;
export const LOT = 902;
/** The number SCADA is done with (`doneId`): 32 bits, as the lot. */
export const DONE_ID = 904;
export const VALUES = 1000;

export class Plc {
  bits = new Map();
  words = new Map();
  /** Every write of a bit by the SCADA: [address, on, when]. */
  written = [];
  /** The ladder compares `doneId` with its own number, as the sheet says. */
  compares = false;
  idAt = DONE_ID;
  /** Writes that are on their way still: see `holdBack`. */
  kept = [];
  /** `done` was on while `doneId` was of another batch: how many requests. */
  stale = 0;
  /** Commands that wrote one half of the 32 bits of `doneId` only. */
  halves = 0;

  async start() {
    this.sockets = new Set();
    this.server = createServer((socket) => this.#serve(socket));
    await new Promise((done) => this.server.listen(0, "127.0.0.1", done));
    this.port = this.server.address().port;
  }

  stop() {
    for (const socket of this.sockets) socket.destroy();
    this.server?.close();
  }

  /** Ends every connection, and takes none until `gone` is set back. */
  cut() {
    this.gone = true;
    for (const socket of this.sockets) socket.destroy();
  }

  bit(address) {
    return this.bits.get(address) ?? false;
  }

  word(address) {
    return this.words.get(address) ?? 0;
  }

  i32(address, value) {
    this.words.set(address, value & 0xffff);
    this.words.set(address + 1, (value >>> 16) & 0xffff);
  }

  /** The 32 bits at `address`. */
  long(address) {
    return this.word(address) | (this.word(address + 1) << 16);
  }

  /**
   * The next write for which `which(device, address, value)` is true does not
   * arrive, and is not answered: the Hub runs out of time. `late` delivers it,
   * after whatever was written since. `device` is "M" or "D". `then` is given
   * what was held back, at that moment.
   */
  holdBack(which, then) {
    this.keeps = which;
    this.keptThen = then;
  }

  /** What was held back, or one of it, arrives now: `{ writes, ms }` of each. */
  late(only) {
    const now = this.kept.filter((one) => !only || one === only);
    this.kept = this.kept.filter((one) => !now.includes(one));
    const { silent } = this;
    for (const { arrive } of now) arrive();
    this.silent = silent;
    return now.map(({ writes, at }) => ({ writes, ms: Date.now() - at }));
  }

  times(address) {
    return this.written.filter(([at, on]) => at === address && on).length;
  }

  /** Puts the batch and raises the request: the values first. */
  raise(lot, values) {
    this.lot = lot;
    this.i32(LOT, lot);
    values.forEach((value, i) => this.words.set(VALUES + i, value & 0xffff));
    this.bits.set(REQ, true);
  }

  /** `done`, `ng <errorCode>`, or nothing within the time. */
  async answer(ms) {
    let stale = false;
    for (const end = Date.now() + ms; Date.now() < end; await delay(5)) {
      if (this.compares) {
        // Only all three together: `done`, no `ng`, and its own number.
        if (this.bit(NG)) return `ng ${this.word(ERR)}`;
        if (!this.bit(DONE)) continue;
        if (this.long(this.idAt) === this.lot) return "done";
        if (!stale) this.stale++;
        stale = true;
        continue;
      }
      if (this.bit(DONE)) return "done";
      if (this.bit(NG)) return `ng ${this.word(ERR)}`;
    }
    return "none";
  }

  /** Takes the request off and sees the answers off: no other one before. */
  async clear(ms = 240_000) {
    this.bits.set(REQ, false);
    for (const end = Date.now() + ms; Date.now() < end; await delay(5)) {
      if (!this.bit(DONE) && !this.bit(NG)) return true;
    }
    throw Error("the answer stays on");
  }

  /** One request and its answer, as the ladder on the signal sheet. */
  async ask(lot, values, ms = 20_000) {
    const from = Date.now();
    this.raise(lot, values);
    const answer = await this.answer(ms);
    const took = Date.now() - from;
    await delay(this.hold ?? 250);
    const cleared = await this.clear();
    await delay(this.hold ?? 250);
    return { answer, took, cleared };
  }

  #serve(socket) {
    if (this.gone) return void socket.destroy();
    this.sockets.add(socket);
    socket.on("close", () => this.sockets.delete(socket));
    socket.on("error", () => {});
    socket.setNoDelay(true);
    let rest = Buffer.alloc(0);
    socket.on("data", (data) => {
      rest = Buffer.concat([rest, data]);
      // 13 bytes up to the length, which counts the 2 bytes of the CPU timer.
      while (rest.length >= 13 && rest.length >= 13 + rest.readUInt16LE(11)) {
        const end = 13 + rest.readUInt16LE(11);
        const [code, payload] = this.#run(rest.subarray(15, end));
        const head = Buffer.from(rest.subarray(0, 15));
        head[0] = 0xd4;
        head.writeUInt16LE(2 + payload.length, 11);
        head.writeUInt16LE(code, 13);
        if (!this.hang && !this.silent)
          socket.write(Buffer.concat([head, payload]));
        this.silent = false;
        rest = rest.subarray(end);
      }
    });
  }

  #run(command) {
    const [code, sub] = [command.readUInt16LE(0), command.readUInt16LE(2)];
    const [inBits, field] = [(sub & 1) !== 0, (sub & 2) !== 0 ? 6 : 4];
    const body = command.subarray(4);
    const device = (at) => [
      body[at + (field === 6 ? 4 : 3)],
      body.readUIntLE(at, 3),
    ];
    if (code === 0x0401 || code === 0x1401) {
      const [[kind, start], count] = [device(0), body.readUInt16LE(field)];
      if (kind !== (inBits ? M : D)) return [WRONG_COMMAND, Buffer.alloc(0)];
      if (code === 0x0401) return [OK, this.#read(inBits, start, count)];
      const data = Buffer.from(body.subarray(field + 2));
      const writes = Array.from({ length: count }, (_, i) =>
        inBits
          ? ["M", start + i, ((data[i >> 1] >> (i % 2 ? 0 : 4)) & 1) === 1]
          : ["D", start + i, data.readUInt16LE(i * 2)],
      );
      this.#write(writes);
      return [OK, Buffer.alloc(0)];
    }
    if (code === 0x0403 && !inBits) {
      const out = [];
      for (let i = 0; i < body[0] + body[1]; i++) {
        const [kind, start] = device(2 + i * field);
        for (let word = 0; word < (i < body[0] ? 1 : 2); word++)
          out.push(this.#one(kind, start, word));
      }
      const words = Buffer.alloc(out.length * 2);
      out.forEach((word, i) => words.writeUInt16LE(word, i * 2));
      return [OK, words];
    }
    if (code === 0x1402 && inBits) {
      const writes = [];
      for (
        let i = 0, at = 1;
        i < body[0];
        i++, at += field + (field === 6 ? 2 : 1)
      ) {
        writes.push(["M", device(at)[1], body[at + field] === 1]);
      }
      this.#write(writes);
      return [OK, Buffer.alloc(0)];
    }
    return [WRONG_COMMAND, Buffer.alloc(0)];
  }

  #one(kind, start, word) {
    if (kind === D) return this.word(start + word);
    let bits = 0;
    for (let i = 0; i < 16; i++)
      if (this.bit(start + word * 16 + i)) bits |= 1 << i;
    return bits;
  }

  #read(inBits, start, count) {
    const out = Buffer.alloc(inBits ? (count + 1) >> 1 : count * 2);
    for (let i = 0; i < count; i++) {
      if (!inBits) out.writeUInt16LE(this.word(start + i), i * 2);
      else if (this.bit(start + i)) out[i >> 1] |= i % 2 ? 1 : 16;
    }
    return out;
  }

  /** One command of the Hub: all of it, or none of it yet. */
  #write(writes) {
    const arrive = () => {
      const ids = writes.filter(
        ([device, at]) => device === "D" && (at | 1) === (this.idAt | 1),
      );
      if (ids.length === 1) this.halves++;
      for (const [device, at, value] of writes) {
        if (device === "M") this.#put(at, value);
        else this.words.set(at, value);
      }
      // As `onWrite`, when `doneId` is there.
      if (ids.length && this.onId?.()) this.silent = true;
    };
    if (this.keeps && writes.some((write) => this.keeps(...write))) {
      this.keeps = null;
      this.silent = true;
      const one = { writes, arrive, at: Date.now() };
      this.kept.push(one);
      this.keptThen?.(one);
    } else arrive();
  }

  #put(address, on) {
    this.bits.set(address, on);
    this.written.push([address, on, Date.now()]);
    // The answer to a write that `onWrite` takes never comes.
    if (this.onWrite?.(address, on)) this.silent = true;
  }
}
