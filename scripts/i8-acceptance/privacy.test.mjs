import { mkdtempSync, writeFileSync, unlinkSync, rmdirSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import test from "node:test";
import {
  auditOutput,
  checkProfile,
  checkText,
  rejectedPassword,
} from "./privacy.mjs";

test("UI diagnostics refuse credentials without printing the match", () => {
  for (const example of [
    rejectedPassword,
    "op1-password-1",
    "eng2-password-1",
    "scada_" + "b".repeat(64),
    "bis1_" + "a".repeat(64),
    "al_" + "N".repeat(22),
    "Bearer " + "z".repeat(24),
    "eyJtest.payload.signature",
    '{"sessionToken":"01234567-0000-0000-abcd-0123456789ab"}',
  ]) {
    assert.throws(() => checkText(example), {
      message: "I8 credential detected in test output",
    });
  }
  checkText("利用者名かパスワードが違います。");
});

test("output checks cover split writes on both pipes and browser diagnostics", async () => {
  for (const source of ["stdout", "stderr", "console", "pageerror", "clean"]) {
    const audit = auditOutput();
    const child = { stdout: new PassThrough(), stderr: new PassThrough() };
    const page = new EventEmitter();
    audit.child(child);
    audit.page(page);
    if (source === "console")
      page.emit(source, { text: () => rejectedPassword });
    else if (source === "pageerror")
      page.emit(source, new Error(rejectedPassword));
    else if (source !== "clean") {
      child[source].write("scada_" + "e".repeat(40));
      child[source].write("e".repeat(24));
    }
    child.stdout.end("normal");
    child.stderr.end("offline");
    if (source === "clean") await audit.finish();
    else
      await assert.rejects(audit.finish(), {
        message: "I8 credential detected in process or WebView2 output",
      });
  }
});

test("host profile checks cover UTF-8 and Windows UTF-16 logs", () => {
  const dir = mkdtempSync(join(tmpdir(), "i8-log-"));
  const file = join(dir, "sample.log");
  try {
    writeFileSync(file, "terminal_registration_invalid");
    checkProfile(dir);
    for (const encoding of ["utf8", "utf16le"]) {
      writeFileSync(file, rejectedPassword, encoding);
      assert.throws(() => checkProfile(dir), /credential detected/);
    }
  } finally {
    unlinkSync(file);
    rmdirSync(dir);
  }
});
