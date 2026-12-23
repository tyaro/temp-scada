/**
 * 警報の定義を警報サーバーへ適用する host の口（#480 P6b-4a、
 * docs/design/runtime/alarm-server-connection.md §4）。画面（「警報サーバー」の節・
 * ログインの小窓・差分の確認・応答の文）は P6b-4b で、ここは型と薄い口だけ。
 *
 * - 送る列（bit の定義だけ、元の順、保存済みの JSON のまま）と hash は host が
 *   保存済みの Project から作る。webview は `fileId` で Project を名指すだけ。
 * - `If-Match` は画面が見た `GET` の `ETag`（`applied.etag`）。412 で自動で読み直して
 *   送り直さない。応答が来なければ host が読み直し、送った版と同じときだけ「適用済み」。
 * - 訳（#607 L5b、alarm-translation.md §4）は警報サーバーへ送らず、scada-server が持つ。
 *   画面は、確かめた訳の hash と適用済みの訳の版（`basis`）を返す。
 */

/** 適用済みの版（server 経由の `GET`）。 */
export interface AlarmAppliedVersion {
  readonly projectId: string;
  readonly revision: number;
  readonly hash: string;
  readonly etag: string;
  readonly appliedAtMs: number;
  readonly appliedBy: string | null;
  readonly applyGeneration: number;
  readonly definitions: readonly unknown[];
}

export type AlarmDefinitionsState =
  | ({ readonly kind: "applied" } & AlarmAppliedVersion)
  | { readonly kind: "not_applied" }
  | { readonly kind: "unknown_hub" };

export interface AlarmDefinitions {
  readonly connectionId: string;
  readonly hubId: string;
  readonly state: AlarmDefinitionsState;
}

/** 送る列。`indexes[i]` は `definitions[i]` の Project の `alarms.definitions` の行。 */
export interface AlarmSending {
  readonly projectId: string;
  readonly definitions: readonly unknown[];
  readonly indexes: readonly number[];
  readonly hash: string;
}

/** 送る列に入れなかった定義（上下限など。「警報サーバー未対応のため適用しません」）。 */
export interface AlarmExcludedDefinition {
  readonly index: number;
  readonly id: string | null;
  readonly name: string | null;
}

export type AlarmApplyRefusal =
  | "unknownFile"
  | "invalidProject"
  | "noDefinitions"
  | "notCanonical"
  | "projectChanged"
  | "otherProject"
  | "notOtherProject";

export type AlarmApplyComparison =
  "same" | "differs" | "otherProject" | "notApplied" | "unknownHub";

/**
 * 保存済みの Project の訳と適用済みの訳の比べ。`withDefinitions` は定義が未適用
 * （定義の適用で一緒に適用する）、`unreadable` は適用済みの訳を読めない（原文で表示中）。
 * `notStored` は運転の表示は同じだが、server の保存ファイルがその訳でなくなっている。
 */
export type AlarmTranslationsComparison =
  "same" | "differs" | "withDefinitions" | "unreadable" | "notStored";

export interface AlarmTranslationsStatus {
  readonly comparison: AlarmTranslationsComparison;
  /** 適用済みの訳の版。無ければ null、読めなければ `unreadable`。 */
  readonly basis: string | null;
  /** 保存済みの Project の訳の hash と、訳のある警報の数。 */
  readonly textsHash: string;
  readonly count: number;
  /** 適用済みの定義の警報に、いま使われる訳があるか。 */
  readonly showing: boolean;
}

/** `server_alarm_definitions_status` の答え。 */
export interface AlarmApplyStatus {
  readonly definitions: AlarmDefinitions;
  readonly sending: AlarmSending | null;
  readonly refusal: AlarmApplyRefusal | null;
  readonly excluded: readonly AlarmExcludedDefinition[];
  readonly comparison: AlarmApplyComparison | null;
  /** 適用で送る revision（送らない・引き継ぎのときは null）。 */
  readonly revision: number | null;
  /** 送る列が無ければ null。 */
  readonly translations: AlarmTranslationsStatus | null;
}

/** 適用の答えの版。 */
export interface AlarmApplyVersion {
  readonly projectId: string;
  readonly revision: number;
  readonly hash: string;
  readonly appliedAtMs: number;
  readonly appliedBy: string | null;
  readonly applyGeneration: number;
}

/** 警報サーバーの 200（`unchanged` は同じ版で何もしなかった）。 */
export interface AlarmDefinitionsApplied {
  readonly connectionId: string;
  readonly hubId: string;
  readonly etag: string | null;
  readonly unchanged: boolean;
  readonly applied: AlarmApplyVersion;
  readonly added: readonly string[];
  readonly changed: readonly string[];
  readonly removed: readonly string[];
  readonly displayChanged: readonly string[];
  readonly ended: readonly string[];
}

/** 定義と一緒の訳の適用の結果。失敗しても定義の結果は変わらない。 */
export type AlarmTranslationsOutcome =
  | { readonly status: "applied" }
  | { readonly status: "unchanged" }
  | { readonly status: "failed"; readonly error: { readonly code: string } };

/** 訳だけの適用の結果。 */
export type AlarmTranslationsApplyOutcome =
  | { readonly status: "applied" }
  | { readonly status: "unchanged" }
  | { readonly status: "refused"; readonly reason: AlarmApplyRefusal };

export type AlarmApplyOutcome =
  | {
      readonly status: "applied";
      readonly answer: AlarmDefinitionsApplied;
      readonly translations: AlarmTranslationsOutcome;
    }
  | {
      readonly status: "alreadyApplied";
      readonly translations: AlarmTranslationsOutcome;
    }
  | {
      readonly status: "appliedWithoutAnswer";
      readonly definitions: AlarmDefinitions;
      readonly translations: AlarmTranslationsOutcome;
    }
  | {
      readonly status: "notAppliedWithoutAnswer";
      readonly definitions: AlarmDefinitions | null;
    }
  | { readonly status: "refused"; readonly reason: AlarmApplyRefusal };

/** 画面が見た `GET` の版。適用のときに host へ返す。 */
export interface AlarmAppliedBasis {
  readonly etag: string;
  readonly projectId: string;
  readonly revision: number;
  readonly hash: string;
}

/** 画面が見た `GET` の版（未適用なら null）。 */
export function appliedBasisOf(
  definitions: AlarmDefinitions,
): AlarmAppliedBasis | null {
  const state = definitions.state;
  if (state.kind !== "applied") return null;
  return {
    etag: state.etag,
    projectId: state.projectId,
    revision: state.revision,
    hash: state.hash,
  };
}

/**
 * 適用・引き継ぎの要求: 画面が見た `GET`、確かめた送り先の Project の id と hash
 * （hash は定義だけを覆うので、Project の id も照らす。#549 Codex）、見せていたセッション。
 */
export interface AlarmApplyRequest {
  readonly fileId: number;
  readonly definitions: AlarmDefinitions;
  readonly projectId: string;
  readonly hash: string;
  /** 確かめた訳の hash と、画面が見た適用済みの訳の版。 */
  readonly textsHash: string;
  readonly basis: string | null;
  readonly generation: number;
}

/** 警報サーバーの `invalid_definitions` の 1 件（`index` は送った列の番号）。 */
export interface AlarmDefinitionProblem {
  readonly index: number;
  readonly id?: string | null;
  readonly field: string;
  readonly code: string;
  readonly message: string;
}

/** 警報サーバーが断ったときの状態と `kind`（server がそのまま返す）。 */
export interface AlarmApplyRejection {
  readonly status: number;
  readonly kind: string;
  readonly problems: readonly AlarmDefinitionProblem[];
  readonly currentEtag: string | null;
  readonly currentProjectId: string | null;
}

/** host の誤り（`alarm_rejected` なら上流の状態と本文を持つ）。 */
interface ServerErrorShape {
  readonly code?: unknown;
  readonly upstream?: { readonly status?: unknown; readonly body?: unknown };
}

const text = (value: unknown): string | null =>
  typeof value === "string" ? value : null;

/** `alarm_rejected` の誤りから警報サーバーの断りを読む。それ以外は null。 */
export function alarmApplyRejectionOf(
  error: unknown,
): AlarmApplyRejection | null {
  if (typeof error !== "object" || error === null) return null;
  const shape = error as ServerErrorShape;
  if (shape.code !== "alarm_rejected" || !shape.upstream) return null;
  const status = shape.upstream.status;
  const body = (shape.upstream.body ?? {}) as Record<string, unknown>;
  if (typeof status !== "number") return null;
  return {
    status,
    kind: text(body.kind) ?? "",
    problems: Array.isArray(body.problems)
      ? (body.problems as AlarmDefinitionProblem[])
      : [],
    currentEtag: text(body.current_etag),
    currentProjectId: text(body.current_project_id),
  };
}

/** 上流の `problems.index`（送った列の番号）を Project の行に戻す。範囲外は null。 */
export function projectRowOf(
  sending: AlarmSending,
  problemIndex: number,
): number | null {
  return sending.indexes[problemIndex] ?? null;
}

type Invoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;

export interface AlarmDefinitionsApplyPort {
  status(fileId: number): Promise<AlarmApplyStatus>;
  apply(request: AlarmApplyRequest): Promise<AlarmApplyOutcome>;
  takeover(request: AlarmApplyRequest): Promise<AlarmApplyOutcome>;
  /** 訳だけを、画面が見た適用済みの定義へ適用する。 */
  applyTranslations(
    request: AlarmApplyRequest,
  ): Promise<AlarmTranslationsApplyOutcome>;
}

function confirmedArgs(request: AlarmApplyRequest): Record<string, unknown> {
  return {
    fileId: request.fileId,
    connectionId: request.definitions.connectionId,
    // 確かめた Hub。同じ接続のまま Hub が替わったら送らない（#549 オーナー）。
    hubId: request.definitions.hubId,
    projectId: request.projectId,
    hash: request.hash,
    textsHash: request.textsHash,
    basis: request.basis,
    generation: request.generation,
  };
}

function applyArgs(request: AlarmApplyRequest): Record<string, unknown> {
  return {
    ...confirmedArgs(request),
    applied: appliedBasisOf(request.definitions),
  };
}

export function alarmDefinitionsApplyPort(
  invoke: Invoke,
): AlarmDefinitionsApplyPort {
  return {
    status: async (fileId) =>
      (await invoke("server_alarm_definitions_status", {
        fileId,
      })) as AlarmApplyStatus,
    apply: async (request) =>
      (await invoke(
        "server_alarm_definitions_apply",
        applyArgs(request),
      )) as AlarmApplyOutcome,
    takeover: async (request) =>
      (await invoke(
        "server_alarm_definitions_takeover",
        applyArgs(request),
      )) as AlarmApplyOutcome,
    applyTranslations: async (request) => {
      const applied = appliedBasisOf(request.definitions);
      // 定義が未適用なら、訳を結び付ける版が無い。
      if (!applied) return { status: "refused", reason: "projectChanged" };
      return (await invoke("server_alarm_translations_apply", {
        ...confirmedArgs(request),
        revision: applied.revision,
      })) as AlarmTranslationsApplyOutcome;
    },
  };
}
