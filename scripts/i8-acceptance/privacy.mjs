// Only disposable loopback fixtures. Never repeat the matched text in a failure.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { finished } from "node:stream/promises";
import { expect } from "@playwright/test";

export const rejectedPassword = "i8-rejected-password-93";
const sensitive =
  /i8-rejected-password-93|(?:op1|eng2?)-password-1|(?:scada|bis1)_[0-9a-f]{64}|\bal_[\w-]{16,}|\b(?:session[_-]?)?token["']?\s*[:=]\s*["']?[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}|Bearer\s+[\w.-]{16,}|eyJ[\w-]+\.[\w-]+\.[\w-]+/i;
export function checkText(text) {
  if (sensitive.test(text))
    throw Error("I8 credential detected in test output");
}

// After process exit inspect the disposable host profile, including log DBs.
// Never follow links into other profiles or inspect browser caches.
export function checkProfile(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) checkProfile(path);
    if (entry.isFile()) {
      const bytes = readFileSync(path);
      checkText(bytes.toString("utf8"));
      checkText(bytes.toString("utf16le"));
    }
  }
}

// Buffer only a small overlap so split tokens cannot evade the check.
export function auditOutput() {
  let leaked = false;
  const drains = [];
  function inspect(text) {
    if (sensitive.test(text)) leaked = true;
  }
  return {
    child(child) {
      for (const stream of [child.stdout, child.stderr]) {
        let tail = "";
        stream.setEncoding("utf8");
        stream.on("data", (chunk) => {
          const text = tail + chunk;
          inspect(text);
          tail = text.slice(-256);
        });
        drains.push(finished(stream));
      }
    },
    page(page) {
      page.on("console", (msg) => inspect(msg.text()));
      page.on("pageerror", (error) => inspect(error.message));
    },
    async finish() {
      await Promise.all(drains);
      if (leaked)
        throw Error("I8 credential detected in process or WebView2 output");
    },
  };
}

// Read only the same public session view used by the UI. Never return its body.
export async function sessionShown(page, expected) {
  await expect
    .poll(
      () =>
        page.evaluate(async () => {
          const view = await window.__TAURI_INTERNALS__.invoke(
            "server_alarm_session",
          );
          if (view === null) return false;
          if ("token" in view || "password" in view)
            throw Error("private field in session view");
          return true;
        }),
      { timeout: 15000 },
    )
    .toBe(expected);
}
