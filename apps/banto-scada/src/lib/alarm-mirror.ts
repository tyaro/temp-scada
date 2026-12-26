/**
 * One condition as the host sends it (`scada_alarm::ConditionState`, design §4.1).
 * The display state is not sent; `alarm-view.ts` derives it with the same rule.
 */
export interface AlarmConditionState {
  readonly active: boolean;
  readonly occurrence: string | null;
  readonly recurrence: number;
  readonly acked: boolean;
  readonly timer: {
    readonly kind: "onDelay" | "offDelay";
    readonly dueMs: number;
  } | null;
  /** Condition-level reason it cannot be evaluated (initialValue, stale, bad, ...). */
  readonly unavailable: string | null;
  readonly reportedUnavailable: string | null;
  readonly orderKey: {
    readonly generation: number;
    readonly seq: number;
  } | null;
  readonly occurredAtMs: number | null;
  readonly observation: unknown;
  /** scada-server の写し（#480 P6b-2b）: この change の events が評価不能の間に変わった
   * 印を付けた（`detail.changedWhileUnavailable`）。一覧の行に印を出す（P6b-2c）。 */
  readonly changedWhileUnavailable?: boolean;
  /** scada-server の写しだけ: 適用中の定義の ACK の要否。 */
  readonly ackMode?: string;
  /** scada-server の写しだけ: 適用中の定義の種別と区分（`{}`・null は無し）。 */
  readonly labels?: Readonly<Record<string, string>> | null;
}

/** Display information of an applied condition (`alarm_db::ConditionDisplay`). */
export interface AlarmConditionDisplay {
  readonly name: string;
  readonly message: string;
  readonly severity: string;
  readonly limitLabel: string | null;
}

/** The alarm host is authoritative. A missed event always requests a full snapshot. */
export interface AlarmSnapshot {
  readonly monitored: { readonly projectId: string } | null;
  readonly applied: {
    readonly projectId: string;
    readonly projectRevision: number;
    readonly appliedAtMs: number;
    readonly definitionsHash?: string;
    /** Keyed by condition id. */
    readonly displays: Readonly<Record<string, AlarmConditionDisplay>>;
    /** 適用済みの訳（#607 L5b-2）。`displays` は原文のまま。選ぶのは `alarmTextOf`。 */
    readonly texts?: import("./alarm-text").AlarmTexts;
  } | null;
  readonly engine: {
    readonly session: { readonly id: string; readonly generation: number };
    readonly seq: number;
    /** Engine-level reason it cannot evaluate (disconnected, receiveLost). */
    readonly unavailable: string | null;
    readonly conditions: Readonly<Record<string, AlarmConditionState>>;
  } | null;
  readonly status: string;
  readonly pendingConditionChanges: boolean;
  readonly pendingDisplayChanges: boolean;
  /** The monitored saved file cannot be read as that Project; both flags above are false. */
  readonly pendingUnknown: boolean;
  /** The alarm DB cannot be written; ACK and apply are refused meanwhile. */
  readonly historyWriteFailure: {
    readonly sinceWallMs: number;
    readonly unrecordedEvents: number;
  } | null;
  /** Rereads of the current values keep failing; evaluation continues. */
  readonly rereadFailure: {
    readonly sinceWallMs: number;
    readonly failures: number;
  } | null;
  /** The terminal buzzer (design §6). The desktop host always sends it;
   * absent reads as `quiet`. */
  readonly buzzer?: AlarmBuzzerStatus;
  /** The buzzer sound (terminal settings design §5). The desktop host
   * always sends it; absent reads as the default beep. */
  readonly buzzerSound?: AlarmBuzzerSound;
  /** scada-server の写しだけ（#480 P6b-2c）。 */
  readonly server?: ServerAlarmInfo;
}

/** 警報サーバーの Engine の状態（写しの `engine`、change ごとに新しくなる）。 */
export interface ServerAlarmEngineInfo {
  /** `running`・`reconciling`・`unavailable`・`not_applied` など上流の値のまま。 */
  readonly state: string;
  /** `reconciling` の残りのタグ数。 */
  readonly pendingReconcile: number | null;
  /** 警報サーバーが履歴に書けない理由（「履歴に書けません」）。 */
  readonly storeError: string | null;
}

/** scada-server の写しの付帯の情報（#480 P6b-2c、警報サーバー接続の設計 §5.1）。 */
export interface ServerAlarmInfo {
  /** 端末と server の両方が現在の写しを持つ。PLC の品質とは別。 */
  readonly current: boolean;
  readonly scadaAck?: boolean;
  readonly embedded?: boolean;
  /** 同じ Project の履歴でも、別の Hub の写しには引き継がない。 */
  readonly hubId?: string | null;
  /**
   * この写しの警報サーバーの接続の id（写しが無ければ null）。ACK はこの snapshot から
   * 行を出したときの id で送る（#548 オーナー。行と id を別々に取り直さない）。
   */
  readonly connectionId: string | null;
  /**
   * この写しを取ったときの履歴の位置（#480 L1）。後の change の `events` は `seq` + 1 から
   * 続く。change を当てても進めない（続きは `alarm-history-tail.ts` が持つ）。古い版には無い。
   */
  readonly history?: { readonly id: string; readonly seq: number };
  readonly engine: ServerAlarmEngineInfo | null;
  /** server が警報サーバーから最後に受けた時刻（Unix ms）。 */
  readonly lastReceivedMs: number | null;
  /**
   * この端末が知らせを取りこぼし、取り直しで回復した間（最近のもの、古い順）。`id` は
   * 取りこぼしごとに進む。どの snapshot も回復済みの間をすべて持つので、画面に採られ
   * なかった snapshot があっても間を失わない（#547 Codex）。窓はまだ見ていない `id` の
   * 間を消されるまで案内する（端末だけの表示）。
   */
  readonly missed: readonly AlarmMissedGap[] | null;
}

/** この端末の取りこぼしの、回復した一つの間（[`ServerAlarmInfo`] の `missed`）。 */
export interface AlarmMissedGap {
  readonly id: number;
  readonly fromMs: number;
  readonly toMs: number;
}

/** `ringing`: an unacked occurrence sounds; `silenced`: stopped on this
 * terminal until a new or reoccurred one; `quiet`: nothing to sound. */
export type AlarmBuzzerStatus = "ringing" | "silenced" | "quiet";

/** The saved sound kind, and why the default beep plays instead of the
 * imported sound (`null` when it does not). */
export interface AlarmBuzzerSound {
  readonly kind: "default" | "custom";
  readonly fallback: "fileUnreadable" | "hashMismatch" | "invalidWav" | null;
}

export interface AlarmChange {
  readonly session: { readonly id: string; readonly generation: number };
  readonly seq: number;
  readonly conditions: Readonly<Record<string, AlarmConditionState | null>>;
  readonly engineUnavailable: string | null;
  readonly applied?: AlarmSnapshot["applied"];
  /** scada-server の写しだけ: この変化で履歴に書かれた出来事（古い順）。 */
  readonly events?: readonly import("./project-file-service").AlarmEventRead[];
  /** scada-server の写しだけ: change の `engine`。 */
  readonly serverEngine?: ServerAlarmEngineInfo;
}

export type ChangeDecision = "applied" | "ignored" | "refresh";

export class AlarmMirror {
  current: AlarmSnapshot | null = null;
  private stoppedGeneration: number | null = null;

  acceptSnapshot(next: AlarmSnapshot): boolean {
    const oldGeneration = this.current?.engine?.session.generation;
    const nextGeneration = next.engine?.session.generation;
    if (
      nextGeneration !== undefined &&
      this.stoppedGeneration !== null &&
      nextGeneration <= this.stoppedGeneration
    )
      return false;
    if (
      oldGeneration !== undefined &&
      nextGeneration !== undefined &&
      nextGeneration < oldGeneration
    )
      return false;
    if (
      oldGeneration === nextGeneration &&
      this.current?.engine &&
      next.engine &&
      next.engine.seq < this.current.engine.seq
    )
      return false;
    if (nextGeneration === undefined && oldGeneration !== undefined)
      this.stoppedGeneration = Math.max(
        this.stoppedGeneration ?? oldGeneration,
        oldGeneration,
      );
    if (nextGeneration !== undefined) this.stoppedGeneration = null;
    this.current = next;
    return true;
  }

  acceptChange(change: AlarmChange): ChangeDecision {
    const snapshot = this.current;
    const engine = snapshot?.engine;
    if (!snapshot || !engine) return "refresh";
    if (change.session.generation < engine.session.generation) return "ignored";
    if (
      change.session.generation > engine.session.generation ||
      change.session.id !== engine.session.id
    )
      return "refresh";
    if (change.seq <= engine.seq) return "ignored";
    if (change.seq !== engine.seq + 1) return "refresh";
    if (change.applied) return "refresh";
    const conditions: Record<string, AlarmConditionState> = {
      ...engine.conditions,
    };
    for (const [id, state] of Object.entries(change.conditions)) {
      if (state === null) delete conditions[id];
      else conditions[id] = state;
    }
    this.current = {
      ...snapshot,
      applied: change.applied ?? snapshot.applied,
      ...(snapshot.server && change.serverEngine
        ? { server: { ...snapshot.server, engine: change.serverEngine } }
        : {}),
      engine: {
        ...engine,
        seq: change.seq,
        unavailable: change.engineUnavailable,
        conditions,
      },
    };
    return "applied";
  }
}
