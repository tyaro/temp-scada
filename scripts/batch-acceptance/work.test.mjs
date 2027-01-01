import assert from "node:assert/strict";
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { newFolder } from "./work.mjs";

test("a run has a new folder, and leaves what is there as it is", (t) => {
  const work = mkdtempSync(join(tmpdir(), "batch-work-"));
  t.after(() => rmSync(work, { recursive: true }));
  const theirs = join(work, "record");
  mkdirSync(theirs);
  writeFileSync(join(theirs, "kept.txt"), "kept");

  const now = new Date("2027-01-01T07:08:09.123Z");
  const first = newFolder(work, "record", now, 1);
  assert.equal(first, join(work, "record-20270101T070809-1"));
  writeFileSync(join(first, "server.log"), "running");
  // Another run at the same moment has its own.
  const second = newFolder(work, "record", now, 2);
  assert.deepEqual(readdirSync(second), []);
  // The very same name is refused, not emptied.
  assert.throws(() => newFolder(work, "record", now, 1), { code: "EEXIST" });
  assert.equal(readFileSync(join(first, "server.log"), "utf8"), "running");
  assert.equal(readFileSync(join(theirs, "kept.txt"), "utf8"), "kept");
});
