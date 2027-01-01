// Relays that lose answers: one in front of the Hub (HTTP), one in front of
// PostgreSQL. They listen on the loopback only.
import { createServer as createHttp, request } from "node:http";
import { connect, createServer } from "node:net";

const listen = (server) =>
  new Promise((done) =>
    server.listen(0, "127.0.0.1", () => done(server.address().port)),
  );

/** Passes requests to the Hub. What becomes of the answers to `/execute`: */
export class HubRelay {
  /** The next answers that never come: the connection is cut instead. */
  lose = 0;
  /** Answers are kept back until it is off again. */
  hold = false;
  /** The wait before a page of a Dataset is asked for. */
  slowRowsMs = 0;
  /** What the Hub answered to each `/execute`, lost or not. */
  answers = [];
  /** What was sent to each `/execute`. */
  sent = [];

  constructor(port) {
    this.to = port;
  }

  async start() {
    this.server = createHttp((from, back) => void this.#pass(from, back));
    this.port = await listen(this.server);
  }

  stop() {
    this.server?.closeAllConnections();
    this.server?.close();
  }

  async #pass(from, back) {
    const parts = [];
    for await (const part of from) parts.push(part);
    const body = Buffer.concat(parts);
    const execute = from.url.endsWith("/execute");
    if (execute) this.sent.push(JSON.parse(body));
    if (from.url.endsWith("/rows") && this.slowRowsMs) {
      await new Promise((done) => setTimeout(done, this.slowRowsMs));
    }
    const { method, headers, url: path } = from;
    const to = request({
      host: "127.0.0.1",
      port: this.to,
      method,
      path,
      headers,
      agent: false,
    });
    to.on("error", () => from.socket.destroy());
    to.on("response", async (answer) => {
      const got = [];
      for await (const part of answer) got.push(part);
      const text = Buffer.concat(got);
      if (execute) {
        this.answers.push({ status: answer.statusCode, ...JSON.parse(text) });
        if (this.lose > 0) {
          this.lose--;
          from.socket.destroy();
          return;
        }
        while (this.hold) await new Promise((done) => setTimeout(done, 20));
      }
      if (back.destroyed) return;
      back.writeHead(answer.statusCode, answer.headers);
      back.end(text);
    });
    to.end(body);
  }
}

/** Passes connections to PostgreSQL. */
export class PgRelay {
  /** The next COMMITs (not the `READ COMMITTED` of a BEGIN) whose answer never comes; the connection stays open. */
  loseCommits = 0;
  lost = 0;
  pairs = new Set();

  constructor(port) {
    this.to = port;
  }

  async start() {
    this.server = createServer((from) => {
      const to = connect(this.to, "127.0.0.1");
      const pair = [from, to];
      this.pairs.add(pair);
      let silent = false;
      const end = () => {
        from.destroy();
        to.destroy();
        this.pairs.delete(pair);
      };
      for (const socket of pair)
        socket.on("error", end).on("close", end).setNoDelay(true);
      from.on("data", (data) => {
        if (this.loseCommits > 0 && data.includes("COMMIT\0")) {
          this.loseCommits--;
          this.lost++;
          silent = true;
        }
        to.write(data);
      });
      to.on("data", (data) => silent || from.write(data));
    });
    this.port = await listen(this.server);
  }

  cut() {
    for (const [from, to] of this.pairs) {
      from.destroy();
      to.destroy();
    }
  }

  stop() {
    this.cut();
    this.server?.close();
  }
}
