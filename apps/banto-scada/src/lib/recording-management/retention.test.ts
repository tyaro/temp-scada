import { describe, expect, it } from "vitest";
import {
  parseRetentionPreview,
  retentionBlocked,
  retentionOutcome,
  retentionPeriod,
  retentionReport,
  retentionReportText,
  retentionRequest,
  retentionTime,
  type RetentionOutcome,
  type RetentionPreview,
} from "./retention";

const DAY = 86_400_000;
const fresh = {
  kind: "new",
  nowMs: 100 * DAY,
  cutoffMs: 70 * DAY,
  fenceMs: 10 * DAY,
  oldestMs: 10 * DAY,
  latestMs: 99 * DAY,
  policyId: "retention:default",
  retainForMs: 30 * DAY,
};
const pending = {
  ...fresh,
  kind: "resume",
  jobId: "job",
  cutoffMs: 11 * DAY,
  deletedTicks: 512,
};
const preview = (value: object) => parseRetentionPreview(value)!;
const done: RetentionOutcome = {
  outcome: "completed",
  reason: null,
  deletedTicks: 1234,
  fenceMs: 70 * DAY,
  jobPending: false,
};

describe("the preview", () => {
  it("is taken only whole", () => {
    expect(preview(fresh)).toEqual(fresh);
    expect(preview(pending)).toEqual(pending);
    for (const broken of [
      null,
      "new",
      { ...fresh, kind: "other" },
      { ...fresh, cutoffMs: "70" },
      { ...fresh, oldestMs: undefined },
      { ...pending, jobId: undefined },
      { ...pending, cutoffMs: null },
    ])
      expect(parseRetentionPreview(broken)).toBeUndefined();
  });

  it("requests exactly what it shows", () => {
    expect(retentionRequest(preview(fresh))).toEqual({
      kind: "new",
      confirmedCutoffMs: 70 * DAY,
      expectedFenceMs: 10 * DAY,
    });
    expect(retentionRequest(preview(pending))).toEqual({
      kind: "resume",
      jobId: "job",
      cutoffMs: 11 * DAY,
    });
  });

  it("offers nothing when nothing is past the period", () => {
    for (const [change, reason] of [
      [{ cutoffMs: null }, "保持期間がまだ決まっていません"],
      [{ oldestMs: null, latestMs: null }, "記録がありません"],
      [{ oldestMs: 70 * DAY }, "過ぎた記録はありません"],
      [{ cutoffMs: 10 * DAY, oldestMs: 9 * DAY }, "端末の時計"],
    ] as const) {
      const value = preview({ ...fresh, ...change });
      expect(retentionBlocked(value)).toContain(reason);
      expect(retentionRequest(value)).toBeUndefined();
    }
    // An unfinished deletion is ended even with no record left to remove.
    const empty = preview({ ...pending, oldestMs: null, latestMs: null });
    expect(retentionRequest(empty)).toBeDefined();
  });

  it("names the period, and a test period as one", () => {
    expect(retentionPeriod(preview(fresh))).toBe("30日");
    expect(
      retentionPeriod(
        preview({ ...fresh, policyId: "retention:test", retainForMs: 90_000 }),
      ),
    ).toBe("90秒（試験用の保持期間）");
  });
});

it("reads an unexpected answer as a failure that may have left a job", () => {
  expect(retentionOutcome({ ...done, elapsedMs: 5 })).toEqual(done);
  for (const broken of [{}, { ...done, jobPending: undefined }])
    expect(retentionOutcome(broken)).toMatchObject({
      outcome: "failed",
      jobPending: true,
    });
});

// What the host answers for one call (`recording_retention_run`).
describe("the report of a run", () => {
  const stopped = { ok: true, phase: "joined" };
  const resumed = { ok: true, phase: "running", owner: "installed" };
  const ran = { ok: true, ...done };
  const text = (
    stop: object | null,
    run: object | null,
    resume: object | null,
    recording = true,
  ) => retentionReportText(retentionReport({ stop, run, resume }, recording));

  it("tells of a deletion between a stop and a resume", () => {
    expect(text(stopped, ran, resumed)).toEqual({
      failed: false,
      lines: [
        `1,234 回分の記録を消しました（${retentionTime(70 * DAY)} より前）`,
        "記録を再開しました",
      ],
    });
  });

  it("says that a stopped recording stays stopped", () => {
    const seen = text(null, ran, null, false);
    expect(seen.failed).toBe(false);
    expect(seen.lines.at(-1)).toContain("記録は止まったままです");
  });

  it("says that nothing was deleted when the recording did not stop", () => {
    const seen = text({ ok: false, error: "failed" }, null, null);
    expect(seen.failed).toBe(true);
    expect(seen.lines).toContain("何も消していません");
    const other = text({ ok: false, error: "recording_changed" }, null, null);
    expect(other.failed).toBe(true);
    expect(other.lines[0]).toContain("別の記録に替わった");
  });

  it("does not call a recording resumed before it runs", () => {
    const starting = text(stopped, ran, {
      ok: true,
      phase: "starting",
      owner: "owner_unavailable",
    });
    expect(starting.failed).toBe(false);
    expect(starting.lines.join()).not.toContain("再開しました");
    expect(starting.lines[1]).toContain("まだ始まっていません");
    expect(starting.lines[2]).toContain("記録操作の受付");
    // Refused, maybe because something records: not "stopped".
    const refused = text(stopped, ran, { ok: false, error: "not_allowed" });
    expect(refused.failed).toBe(true);
    expect(refused.lines.join()).not.toContain("止まったまま");
  });

  it("tells of a refused or failed deletion before the resume", () => {
    const changed = text(
      stopped,
      { ok: false, error: "retention_changed" },
      resumed,
    );
    expect(changed.failed).toBe(true);
    expect(changed.lines[0]).toContain("何も消していません");
    expect(changed.lines.at(-1)).toBe("記録を再開しました");
    const clock = text(
      stopped,
      { ...ran, outcome: "failed", reason: "clock_unstable" },
      resumed,
    );
    expect(clock.lines[0]).toContain("時計");
    expect(clock.lines[1]).toContain("1,234 回分");
  });

  it("asks to end an unfinished deletion", () => {
    const seen = text(
      stopped,
      { ...ran, outcome: "failed", reason: "store_failed", jobPending: true },
      null,
    );
    expect(seen.failed).toBe(true);
    expect(seen.lines.at(-1)).toContain("前の削除を終える");
  });

  it("says that more is left, and that the resume failed", () => {
    const seen = text(
      stopped,
      { ...ran, outcome: "remaining", reason: "time" },
      { ok: false, error: "hub_unavailable" },
    );
    expect(seen.failed).toBe(true);
    expect(seen.lines[1]).toContain("もう一度実行");
    expect(seen.lines.at(-1)).toContain("記録は止まったままです");
    expect(seen.lines.at(-1)).toContain("Hubから");
  });

  it("does not read an unexpected answer as a success", () => {
    const seen = retentionReportText(retentionReport("?", true));
    expect(seen.failed).toBe(true);
    expect(seen.lines.join()).not.toContain("再開しました");
  });
});
