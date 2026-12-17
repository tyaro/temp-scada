import { describe, expect, it, vi } from "vitest";
import {
  parseRetentionPreview,
  retentionBlocked,
  retentionOutcome,
  retentionPeriod,
  retentionReportText,
  retentionRequest,
  retentionTime,
  runRetention,
  type RetentionOutcome,
  type RetentionPreview,
  type RetentionStage,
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

describe("a run", () => {
  const request = retentionRequest(preview(fresh))!;
  type Answers = { stop?: object; run?: object; resume?: object };
  async function run(recording: boolean, answers: Answers = {}) {
    const calls: string[] = [];
    const stages: RetentionStage[] = [];
    const stop = vi.fn();
    const answer = (name: string, value: object) =>
      vi.fn(async () => {
        calls.push(name);
        return value as never;
      });
    const retentionRun = answer("run", answers.run ?? { ok: true, ...done });
    const report = await runRetention(
      {
        stop: (session) => {
          stop(session);
          calls.push("stop");
          return Promise.resolve(
            (answers.stop ?? { ok: true, phase: "joined" }) as never,
          );
        },
        retentionRun,
        resume: answer(
          "resume",
          answers.resume ?? { ok: true, phase: "running", owner: "installed" },
        ),
      },
      request,
      recording ? "session:a" : null,
      (stage) => stages.push(stage),
    );
    if (recording) expect(stop).toHaveBeenCalledWith("session:a");
    if (calls.includes("run"))
      expect(retentionRun).toHaveBeenCalledWith(request);
    return { calls, stages, ...retentionReportText(report) };
  }

  it("stops, deletes and resumes a running recording", async () => {
    const seen = await run(true);
    expect(seen.calls).toEqual(["stop", "run", "resume"]);
    expect(seen.stages).toEqual(["stop", "delete", "resume"]);
    expect(seen.failed).toBe(false);
    expect(seen.lines).toEqual([
      `1,234 回分の記録を消しました（${retentionTime(70 * DAY)} より前）`,
      "記録を再開しました",
    ]);
  });

  it("leaves a stopped recording stopped", async () => {
    const seen = await run(false);
    expect(seen.calls).toEqual(["run"]);
    expect(seen.lines.at(-1)).toContain("記録は止まったままです");
  });

  it("deletes nothing when the recording does not stop", async () => {
    const seen = await run(true, { stop: { ok: false, error: "failed" } });
    expect(seen.calls).toEqual(["stop"]);
    expect(seen.failed).toBe(true);
    expect(seen.lines).toContain("何も消していません");
  });

  it("neither deletes nor resumes when another recording runs", async () => {
    const seen = await run(true, {
      stop: { ok: false, error: "recording_changed" },
    });
    expect(seen.calls).toEqual(["stop"]);
    expect(seen.failed).toBe(true);
    expect(seen.lines[0]).toContain("別の記録に替わった");
  });

  it("does not call a recording resumed before it runs", async () => {
    const starting = await run(true, {
      resume: { ok: true, phase: "starting", owner: "owner_unavailable" },
    });
    expect(starting.failed).toBe(false);
    expect(starting.lines.join()).not.toContain("再開しました");
    expect(starting.lines[1]).toContain("まだ始まっていません");
    expect(starting.lines[2]).toContain("記録操作の受付");
    // Refused, maybe because something records: not "stopped".
    const refused = await run(true, {
      resume: { ok: false, error: "not_allowed" },
    });
    expect(refused.failed).toBe(true);
    expect(refused.lines.join()).not.toContain("止まったまま");
  });

  it("resumes after a refused or failed deletion", async () => {
    const changed = await run(true, {
      run: { ok: false, error: "retention_changed" },
    });
    expect(changed.calls).toEqual(["stop", "run", "resume"]);
    expect(changed.failed).toBe(true);
    expect(changed.lines[0]).toContain("何も消していません");
    expect(changed.lines.at(-1)).toBe("記録を再開しました");
    const clock = await run(true, {
      run: { ok: true, ...done, outcome: "failed", reason: "clock_unstable" },
    });
    expect(clock.calls).toEqual(["stop", "run", "resume"]);
    expect(clock.lines[0]).toContain("時計");
    expect(clock.lines[1]).toContain("1,234 回分");
  });

  it("does not resume over an unfinished deletion", async () => {
    const seen = await run(true, {
      run: {
        ok: true,
        ...done,
        outcome: "failed",
        reason: "store_failed",
        jobPending: true,
      },
    });
    expect(seen.calls).toEqual(["stop", "run"]);
    expect(seen.failed).toBe(true);
    expect(seen.lines.at(-1)).toContain("前の削除を終える");
  });

  it("says that more is left, and that the resume failed", async () => {
    const seen = await run(true, {
      run: { ok: true, ...done, outcome: "remaining", reason: "time" },
      resume: { ok: false, error: "hub_unavailable" },
    });
    expect(seen.failed).toBe(true);
    expect(seen.lines[1]).toContain("もう一度実行");
    expect(seen.lines.at(-1)).toContain("記録は止まったままです");
    expect(seen.lines.at(-1)).toContain("Hubから");
  });
});
