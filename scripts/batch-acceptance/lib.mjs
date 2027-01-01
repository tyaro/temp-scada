// The isolated parts of the acceptance of the batch records (S10b B6): a Hub
// with its own profile, a PostgreSQL cluster of its own, and the SCADA server.
// All listen on the loopback, in a new folder under `BATCH_WORK`, and only they
// are stopped.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import {
  mkdirSync,
  openSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";

import { DONE, DONE_ID, ERR, LOT, NG, Plc, REQ, VALUES } from "./plc.mjs";
import { HubRelay, PgRelay } from "./relays.mjs";
import { newFolder } from "./work.mjs";

export { delay };
const HERE = import.meta.dirname;
const REPO = resolve(HERE, "../..");
const need = (name) => {
  if (!process.env[name]) throw Error(`${name} is not set; see README.md`);
  return process.env[name];
};
export const WORK = resolve(need("BATCH_WORK"));
const HUB_EXE = resolve(need("BATCH_HUB_EXE"));
const PG_BIN = resolve(need("BATCH_PG_BIN"));
/** The Hub after v0.3.0-alpha.13 permits the writes by group only. */
const BY_GROUP = process.env.BATCH_HUB_WRITES === "group";
/** The PLC and the SCADA use the number that is done with (`doneId`). */
const DONE_IDS = process.env.BATCH_DONE_ID === "1";
const SERVER_EXE = join(REPO, "target/release/examples/batch_acceptance.exe");
const clean = Object.fromEntries(
  Object.entries(process.env).filter(
    ([name]) => !/^(BANTO_|BATCH_|PG|PORT$)/.test(name),
  ),
);

export const results = [];
export function ok(name, good, detail) {
  results.push({ name, ok: Boolean(good), detail });
  const shown =
    detail === undefined ? "" : `  ${JSON.stringify(detail).slice(0, 600)}`;
  console.log(`${good ? "OK  " : "NG  "}${name}${shown}`);
}
export const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** Waits until `look` gives something, or throws after `ms`. */
export async function until(what, look, ms = 30_000) {
  for (const end = Date.now() + ms; ; await delay(50)) {
    const seen = await look();
    if (seen) return seen;
    if (Date.now() > end) throw Error(`not within ${ms} ms: ${what}`);
  }
}

const freePort = () =>
  new Promise((done, failed) => {
    const server = createServer().once("error", failed);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => done(port));
    });
  });

const secret = () => randomBytes(18).toString("base64url");
const kill = (pid) =>
  spawnSync("taskkill", ["/F", "/PID", String(pid)], { windowsHide: true });

class Hub {
  constructor(root, name, port) {
    Object.assign(this, {
      root,
      port,
      url: `http://127.0.0.1:${port}`,
      password: secret(),
    });
    const profile = join(root, "profiles", name);
    for (const part of ["config", "data"])
      mkdirSync(join(profile, part), { recursive: true });
    this.env = {
      ...clean,
      BANTO_HUB_ROOT: root,
      // A name is taken on the whole PC, whatever the root.
      BANTO_HUB_PROFILE: name,
      BANTO_DB: join(profile, "config/hub.sqlite3"),
      BANTO_HUB_DATA: join(profile, "data"),
      BANTO_BIND: "127.0.0.1",
      PORT: String(port),
    };
  }

  createAdmin() {
    const made = spawnSync(
      HUB_EXE,
      ["create-admin", "--username", "b6", "--display-name", "B6"],
      {
        env: this.env,
        input: `${this.password}\n`,
        windowsHide: true,
      },
    );
    if (made.status) throw Error(`create-admin: ${made.stderr}`);
  }

  async start() {
    const args = [
      join(HERE, "launch.py"),
      HUB_EXE,
      `${this.root}.log`,
      join(HERE, "stop.ps1"),
    ];
    const launched = spawn("python", args, {
      env: this.env,
      windowsHide: true,
      stdio: ["pipe", "pipe", "inherit"],
    });
    this.launched = launched;
    this.pid = 0;
    let out = "";
    launched.stdout.on(
      "data",
      (data) => (this.pid = Number((out += data).split(/\s/)[0])),
    );
    this.ended = new Promise((done) =>
      launched.on("exit", () => done(out.trim())),
    );
    await until("the Hub", async () => {
      if (launched.exitCode !== null) throw Error(`the Hub ended: ${out}`);
      const body = { username: "b6", password: this.password };
      const login = await this.ask("POST", "/api/auth/login", body, {}).catch(
        () => null,
      );
      this.token = login?.status === 200 && login.body.token;
      return this.token;
    });
    // As the Windows service does by itself; the desktop application does not.
    if (this.collects) await this.api("POST", "/api/collection/start", {});
  }

  /** As its console's Ctrl+C. */
  async stop() {
    this.launched.stdin.write("stop\n");
    return this.ended;
  }

  async kill() {
    kill(this.pid);
    this.launched.stdin.write("stop\n");
    await this.ended;
  }

  async ask(
    method,
    path,
    body,
    headers = { Authorization: `Bearer ${this.token}` },
  ) {
    const type =
      body === undefined ? {} : { "Content-Type": "application/json" };
    const answer = await fetch(this.url + path, {
      method,
      headers: { "X-Banto-Client": "banto", ...type, ...headers },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await answer.text();
    return { status: answer.status, body: text && JSON.parse(text) };
  }

  async api(method, path, body, more = {}) {
    const headers = { Authorization: `Bearer ${this.token}`, ...more };
    const answer = await this.ask(method, path, body, headers);
    if (answer.status < 300) return answer.body;
    throw Error(
      `${method} ${path}: ${answer.status} ${JSON.stringify(answer.body)}`,
    );
  }

  /** A DB Command or a Dataset, in effect. */
  async resource(name, kind, definition) {
    const made = await this.api("POST", "/api/db-resources", {
      name,
      kind,
      definition,
    });
    return this.activate(made);
  }

  async activate(resource) {
    for (const step of ["validate", "activate"]) {
      const match = { "If-Match": `"${resource.generation}"` };
      resource = await this.api(
        "POST",
        `/api/db-resources/${resource.id}/${step}`,
        {},
        match,
      );
    }
    return resource;
  }

  /** The definition changed in place, or made anew under the same name. */
  async change(resource, definition, anew) {
    const path = `/api/db-resources/${resource.id}`;
    const now = await this.api("GET", path);
    const match = { "If-Match": `"${now.generation}"` };
    const { name, kind } = resource;
    if (!anew)
      return this.activate(await this.api("PUT", path, { definition }, match));
    const disabled = await this.api("POST", `${path}/disable`, {}, match);
    await this.api("DELETE", path, undefined, {
      "If-Match": `"${disabled.generation}"`,
    });
    return this.resource(name, kind, definition);
  }

  accept(more = {}) {
    const ended = {
      transactionsEnded: true,
      replayPrevented: true,
      autoResume: true,
    };
    return this.api("PUT", "/api/db-command-acceptance", {
      enabled: true,
      ...ended,
      ...more,
    });
  }

  acceptance() {
    return this.api("GET", "/api/db-command-acceptance");
  }
}

class Pg {
  constructor(dir, port) {
    Object.assign(this, { dir, port, password: secret() });
  }

  run(exe, args, options = {}) {
    const env = { ...clean, PGPASSWORD: this.password };
    return execFileSync(join(PG_BIN, exe), args, {
      env,
      windowsHide: true,
      ...options,
    });
  }

  create() {
    const file = `${this.dir}.pw`;
    writeFileSync(file, this.password);
    const auth = ["-U", "b6", "-A", "scram-sha-256", "--pwfile", file];
    try {
      this.run(
        "initdb.exe",
        ["-D", this.dir, ...auth, "-E", "UTF8", "--locale=C"],
        {
          stdio: "ignore",
        },
      );
    } finally {
      rmSync(file);
    }
  }

  async start() {
    const log = openSync(`${this.dir}.log`, "a");
    const args = [
      "-D",
      this.dir,
      "-p",
      String(this.port),
      "-c",
      "listen_addresses=127.0.0.1",
    ];
    this.process = spawn(join(PG_BIN, "postgres.exe"), args, {
      env: clean,
      windowsHide: true,
      stdio: ["ignore", log, log],
    });
    this.ended = new Promise((done) => this.process.on("exit", done));
    const port = ["-h", "127.0.0.1", "-p", String(this.port)];
    await until("PostgreSQL", () => {
      const env = { ...clean };
      const ready = spawnSync(join(PG_BIN, "pg_isready.exe"), port, {
        env,
        windowsHide: true,
      });
      return ready.status === 0;
    });
  }

  sql(text, db = "plant") {
    const at = [
      "-h",
      "127.0.0.1",
      "-p",
      String(this.port),
      "-U",
      "b6",
      "-d",
      db,
    ];
    const args = [...at, "-XAt", "-v", "ON_ERROR_STOP=1"];
    const stdio = ["pipe", "pipe", "pipe"];
    const out = this.run("psql.exe", args, {
      input: text,
      stdio,
      encoding: "utf8",
      maxBuffer: 1 << 28,
    });
    return out.trim();
  }

  async stop() {
    this.run("pg_ctl.exe", ["-D", this.dir, "-m", "fast", "-w", "stop"], {
      stdio: "ignore",
    });
    await this.ended;
  }

  /** All its processes at once. */
  async kill() {
    spawnSync("taskkill", ["/F", "/T", "/PID", String(this.process.pid)], {
      windowsHide: true,
    });
    await this.ended;
  }
}

/** The SCADA server: `crates/scada-server/examples/batch_acceptance.rs`. */
class Server {
  #asked = new Map();
  #id = 0;

  async start(setup, log) {
    const process = spawn(SERVER_EXE, [], {
      env: clean,
      windowsHide: true,
      stdio: ["pipe", "pipe", openSync(log, "a")],
    });
    this.process = process;
    this.ended = new Promise((done) => process.on("exit", done));
    process.stdin.on("error", () => {});
    process.stdin.write(`${JSON.stringify(setup)}\n`);
    const ready = new Promise((done) => this.#asked.set("ready", done));
    createInterface({ input: process.stdout }).on("line", (line) => {
      const answer = JSON.parse(line);
      const key = answer.ready ? "ready" : answer.id;
      this.#asked.get(key)?.(answer);
      this.#asked.delete(key);
    });
    const gone = this.ended.then(() =>
      Promise.reject(Error(`the server ended; see ${log}`)),
    );
    gone.catch(() => {});
    this.gone = gone;
    return (await Promise.race([ready, gone])).ready;
  }

  async do(what, more = {}) {
    const id = ++this.#id;
    const answer = new Promise((done) => this.#asked.set(id, done));
    this.process.stdin.write(`${JSON.stringify({ id, do: what, ...more })}\n`);
    const { ok: value, error } = await Promise.race([answer, this.gone]);
    if (error !== undefined) throw Error(`${what}: ${error}`);
    return value;
  }

  async kill() {
    kill(this.process.pid);
    await this.ended;
  }
}

export const AUTOMATION = "0199f900-0000-7000-8000-000000000001";
const COLUMN = { nullable: false };
const own = (name, column, role, dataType, more) => ({
  ...COLUMN,
  name,
  column,
  role,
  dataType,
  ...more,
});

export class Stack {
  /** `columns`: how many values a batch has. `doneId`: see `DONE_IDS`. */
  constructor(name, columns = 20, { doneId = DONE_IDS } = {}) {
    if (doneId) name += "-id";
    Object.assign(this, { name, columns, doneId, dir: newFolder(WORK, name) });
    this.profile = join(this.dir, "server");
    this.numbers = join(this.dir, "numbers.json");
  }

  values(lot) {
    return Array.from(
      { length: this.columns },
      (_, i) => ((lot * 37 + i) % 30_000) - 100,
    );
  }

  /** The list of the value columns of the tables. */
  get names() {
    return Array.from({ length: this.columns }, (_, i) => `c${i}`);
  }

  createTable(name) {
    const columns = this.names
      .map((column) => `${column} integer not null`)
      .join(", ");
    this.pg.sql(`create table p.${name}(seq bigint generated always as identity,
      record_name varchar(32) not null, batch_id integer not null, triggered_at timestamptz not null,
      ${columns}, constraint ${name}_identity unique(record_name, batch_id));
      grant insert, select on p.${name} to hubuser; grant select on p.${name} to reader;`);
  }

  command(table = "batch", more = {}) {
    return {
      connectionId: this.writeTo.id,
      schema: "p",
      table,
      allowInsecureLoopback: true,
      recordName: "line1",
      uniqueConstraint: `${table}_identity`,
      resend: "automatic",
      columns: [
        own("record", "record_name", "recordName", "string", { maxBytes: 32 }),
        own("batch", "batch_id", "batchId", "int32"),
        own("trigger", "triggered_at", "triggeredAt", "timestamp"),
        ...this.names.map((column) => own(column, column, "value", "int32")),
      ],
      ...more,
    };
  }

  async start() {
    const { dir } = this;
    this.plc = new Plc();
    this.plc.compares = this.doneId;
    await this.plc.start();
    this.pg = new Pg(join(dir, "pg"), await freePort());
    this.pg.create();
    await this.pg.start();
    this.pg.sql("create database plant", "postgres");
    const roles = ["hubuser", "reader"].map(
      (
        role,
      ) => `create role ${role} login noinherit password '${this.pg.password}';
        grant usage on schema p to ${role};`,
    );
    this.pg.sql(`create schema p; ${roles.join("\n")}`);
    this.createTable("batch");
    this.pgRelay = new PgRelay(this.pg.port);
    await this.pgRelay.start();

    const hub = new Hub(
      join(dir, "hub"),
      `scada-b6-${this.name}`,
      await freePort(),
    );
    this.hub = hub;
    hub.createAdmin();
    await hub.start();
    const pg = (name, username, port) =>
      hub.api("POST", "/api/plc-connections", {
        name,
        protocol: "postgres",
        enabled: true,
        simulation: false,
        settings: {
          host: "127.0.0.1",
          port,
          database: "plant",
          username,
          password: this.pg.password,
        },
      });
    this.writeTo = await pg("pg", "hubuser", this.pgRelay.port);
    this.readFrom = await pg("pgread", "reader", this.pg.port);
    const plc = await hub.api("POST", "/api/plc-connections", {
      name: "plc",
      protocol: "slmp",
      enabled: true,
      simulation: false,
      settings: {
        host: "127.0.0.1",
        port: this.plc.port,
        cpu_type: "R",
        word_order: "low_high",
      },
    });
    const group = await hub.api("POST", "/api/collection-groups", {
      name: "b",
      plcConnectionId: plc.id,
      periodMs: 100,
      enabled: true,
      ...(BY_GROUP ? { writable: true } : { defaultWritable: true }),
    });
    this.tags = {};
    const tag = async (name, address, dataType, writable = false) => {
      const input = {
        name,
        collectionGroupId: group.id,
        address,
        dataType,
        decimals: 0,
        enabled: true,
        tagKind: "plc",
        ...(BY_GROUP ? {} : { writable }),
      };
      const { id } = await hub.api("POST", "/api/tags", input);
      this.tags[name] = { id, input };
    };
    await tag("req", `M${REQ}`, "bit");
    await tag("done", `M${DONE}`, "bit", true);
    await tag("ng", `M${NG}`, "bit", true);
    await tag("err", `D${ERR}`, "i16", true);
    await tag("lot", `D${LOT}`, "i32");
    await tag("doneid", `D${DONE_ID}`, "i32", true);
    for (let i = 0; i < this.columns; i++)
      await tag(`v${i}`, `D${VALUES + i}`, "i16");
    await hub.api("POST", "/api/collection/start", {});
    hub.collects = true;

    this.log = await hub.resource("batch_log", "command", this.command());
    await hub.accept();
    this.key = (
      await hub.api("POST", "/api/api-keys", { name: "scada", scopes: [] })
    ).key;
    await this.grant();
    this.relay = new HubRelay(hub.port);
    await this.relay.start();
    await this.startServer();
    await this.apply();
    return this;
  }

  /** The administrator of the Hub gives a tag another address. */
  async moveTag(name, address) {
    const { id, input } = this.tags[name];
    input.address = address;
    const made = await this.hub.api("PUT", `/api/tags/${id}`, input);
    // While it collects, the Hub keeps a change until it is applied.
    if (made.queued)
      await this.hub.api(
        "POST",
        `/api/pending-changes/${made.pending.id}/apply`,
        {},
      );
    const tags = await this.hub.api("GET", "/api/tags");
    const now = (tags.items ?? tags).find((tag) => tag.id === id);
    if (now?.address !== address)
      throw Error(`${name} is still at ${now?.address}`);
    // The server reads the list of the tags again.
    await delay(2000);
  }

  /** A key of the database for what there is now. */
  async grant(...more) {
    const grants = [this.log, ...more].map(({ id, contractVersion, kind }) => ({
      resourceId: id,
      contractVersion,
      operations: ["schema", kind === "dataset" ? "rows" : "execute"],
    }));
    const expiresAt = "2099-01-01T00:00:00Z";
    this.keys = (this.keys ?? 0) + 1;
    const made = { name: `scada${this.keys}`, expiresAt, grants };
    const key = await this.hub.api("POST", "/api/db-keys", made);
    this.dbKey = key.secret;
    return key;
  }

  async startServer() {
    this.server = new Server();
    const { profile, numbers, hub, key, relay, dbKey } = this;
    const db = `http://127.0.0.1:${relay.port}`;
    const setup = { profile, numbers, hub: hub.url, key, db, dbKey };
    this.hubId = await this.server.start(setup, join(this.dir, "server.log"));
  }

  project() {
    const example = join(REPO, "examples/read-presentation.project.json");
    const project = JSON.parse(readFileSync(example, "utf8"));
    const tag = (name) => `plc.b.${name}`;
    project.automations = [
      {
        id: AUTOMATION,
        name: "記録",
        enabled: this.enabled ?? true,
        ...(this.perMinute ? { limit: { perMinute: this.perMinute } } : {}),
        trigger: { kind: "risingEdge", tag: tag("req") },
        handshake: {
          done: tag("done"),
          ng: tag("ng"),
          errorCode: tag("err"),
          ...(this.doneId ? { doneId: tag("doneid") } : {}),
          requestOffTimeoutMs: 30_000,
        },
        action: {
          kind: "batchRecord",
          command: "batch_log",
          batchId: tag("lot"),
          values: this.names.map((column, i) => ({
            column,
            tag: tag(`v${i}`),
          })),
        },
      },
    ];
    return JSON.stringify(project);
  }

  async apply() {
    const project = this.project();
    await until(
      "the values of the Hub",
      async () => (await this.server.do("status")).hubId,
    );
    const applied = await this.server.do("apply", { project });
    // A request counts once it was seen off.
    await delay(1000);
    return applied;
  }

  /** A key for what there is now, registered as in the product. */
  async newKey(...more) {
    const key = await this.grant(...more);
    await this.server.do("key", { hubId: this.hubId, key: this.dbKey });
    return key;
  }

  /** Starts the server again with what it had. */
  async serverAgain() {
    await this.startServer();
    await until(
      "the values of the Hub",
      async () => (await this.server.do("status")).hubId,
    );
    await delay(1000);
  }

  ask(lot, ms) {
    return this.plc.ask(lot, this.values(lot), ms);
  }

  /** `done` for each. */
  async asked(...lots) {
    const answers = [];
    for (const lot of lots) answers.push((await this.ask(lot)).answer);
    return answers.every((answer) => answer === "done") || answers;
  }

  /** Asks again, as the signal sheet says, until it is told `done`. */
  async insist(lot, ms = 4000) {
    for (let tries = 1; ; tries++) {
      const { answer } = await this.ask(lot, ms);
      if (answer === "done") return tries;
      if (tries > 30) throw Error(`lot ${lot}: ${answer}`);
    }
  }

  /** No execution is open: the next request is taken. */
  free(ms = 120_000) {
    return until(
      "no execution open",
      async () => (await this.server.do("status")).openExecutions.length === 0,
      ms,
    );
  }

  /** The batches in the table, in the order they were put in. */
  lots(table = "batch") {
    const lots = this.pg.sql(`select batch_id from p.${table} order by seq`);
    return lots ? lots.split(/\r?\n/).map(Number) : [];
  }

  /** The batches whose row is not what the PLC had, or not one row. */
  wrong(lots, table = "batch") {
    const list = this.names.map((column) => `t.${column}`).join(", ");
    const text = this.pg.sql(
      `select json_build_object(batch_id, array[${list}]) from p.${table} t order by seq`,
    );
    const rows = text
      .split(/\r?\n/)
      .filter(Boolean)
      .map((line) => Object.entries(JSON.parse(line))[0]);
    return lots.filter((lot) => {
      const own = rows.filter(([id]) => Number(id) === lot);
      return own.length !== 1 || !same(own[0][1], this.values(lot));
    });
  }

  /** The batch of a lot in the ledger, the newest run first. */
  async batch(lot) {
    for (const run of await this.server.do("runs", { limit: 200 })) {
      const shown = await this.server.do("batch", { run: run.id });
      if (shown && String(shown.batch.batchId) === String(lot)) return shown;
    }
    return null;
  }

  async queue() {
    return (await this.server.do("status")).batches;
  }

  recorded(lot, ms) {
    return until(
      `lot ${lot} recorded`,
      async () => {
        const shown = await this.batch(lot);
        return shown?.batch.state === "recorded" && shown;
      },
      ms,
    );
  }

  async stop() {
    if (this.server?.process?.exitCode === null) await this.server.kill();
    if (this.hub?.launched?.exitCode === null) await this.hub.stop();
    this.relay?.stop();
    this.pgRelay?.stop();
    if (this.pg?.process?.exitCode === null) await this.pg.stop();
    this.plc?.stop();
  }
}

/** Runs `test` with a stack of its own, and leaves what it found in a file. */
export async function accept(name, columns, test, options) {
  const stack = new Stack(name, columns, options);
  ({ name } = stack);
  const from = Date.now();
  let ending = false;
  const end = async () => {
    if (ending) return;
    ending = true;
    await stack
      .stop()
      .catch((error) => ok("the parts ended", false, String(error)));
    const failed = results.filter((result) => !result.ok).length;
    writeFileSync(
      join(stack.dir, "results.json"),
      JSON.stringify(results, null, 1),
    );
    console.log(`置き場: ${stack.dir}`);
    console.log(
      `${name}: ${results.length} 項目, NG ${failed}, ${Math.round((Date.now() - from) / 1000)} 秒`,
    );
    process.exitCode = failed ? 1 : 0;
  };
  // One not waited for yet: the parts are ended all the same.
  process.once("unhandledRejection", (error) => {
    ok("最後まで走る", false, String(error?.stack).slice(0, 1500));
    void end().then(() => process.exit());
  });
  try {
    await stack.start();
    await test(stack);
  } catch (error) {
    ok("最後まで走る", false, String(error.stack).slice(0, 1500));
  } finally {
    await end();
  }
}
