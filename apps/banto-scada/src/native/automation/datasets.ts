/**
 * DB に記録したものの一覧と CSV（S10b B5b、batch-record-list 設計）。読むのは server と
 * host（`src-tauri/src/dataset.rs`）で、ここは条件の形と文だけを決める。
 */
import { serverSettingsRefusedText } from "../server/settings-permission";

export interface Datasets {
  hubId: string;
  /** 読んだ鍵の登録の印（`AutomationStatus.databaseKey`）。替わったら、出しているものも捨てる。 */
  key: string;
  names: string[];
}
export interface DatasetField {
  name: string;
  type: string;
  nullable: boolean;
}
export interface DatasetList {
  hubId: string;
  key: string;
  name: string;
  contractVersion: string;
  args: DatasetField[];
  columns: DatasetField[];
  page: {
    filters: { column: string; ops: string[] }[];
    /** 先頭が既定。 */
    sorts: { column: string; direction: string }[][];
  };
}
export interface DatasetQuery {
  hubId: string;
  key: string;
  name: string;
  contractVersion: string;
  args: { name: string; value: string | null }[];
  filters: { column: string; op: string; value: string | null }[];
  sort: number;
}
/** `token` が無ければ先頭から。 */
export interface DatasetCursor {
  token: string | null;
  pageSize: number;
}
export interface DatasetPage {
  /** NULL は null。 */
  rows: (string | null)[][];
  next: DatasetCursor | null;
}

export interface DatasetHost {
  names(): Promise<Datasets>;
  list(name: string): Promise<DatasetList>;
  page(query: DatasetQuery, cursor: DatasetCursor | null): Promise<DatasetPage>;
  /** 保存先を選ばなければ null。 */
  export(query: DatasetQuery): Promise<{ rows: number } | null>;
  /** 書いた件数。書き出していなければ null。 */
  exportRows(): Promise<number | null>;
  /** 頼むだけ。やめられたかは `export` の答えで分かる。 */
  cancelExport(): Promise<void>;
}

type Invoke = <T>(
  command: string,
  args?: Record<string, unknown>,
) => Promise<T>;

export function createDatasetHost(invoke: Invoke): DatasetHost {
  return {
    names: () => invoke<Datasets>("server_datasets"),
    list: (name) => invoke<DatasetList>("server_dataset", { name }),
    page: (query, cursor) =>
      invoke<DatasetPage>("server_dataset_page", { query, cursor }),
    export: (query) =>
      invoke<{ rows: number } | null>("server_dataset_export", { query }),
    exportRows: () => invoke<number | null>("server_dataset_export_rows"),
    cancelExport: async () => {
      await invoke("server_dataset_export_cancel");
    },
  };
}

/** Hub が DB を待つ分、状態の読みより長く待つ。 */
export const DATASET_ANSWER_MS = 60_000;

const opTexts: Record<string, string> = {
  eq: "と等しい",
  lt: "より小さい（前）",
  lte: "以下（まで）",
  gt: "より大きい（後）",
  gte: "以上（から）",
  isNull: "が NULL",
  isNotNull: "が NULL でない",
};
const TYPES = [
  "bool",
  "int16",
  "int32",
  "int64",
  "decimal",
  "float32",
  "float64",
  "string",
  "timestamp",
];
export const opText = (op: string) => opTexts[op] ?? op;
export const opTakesValue = (op: string) =>
  op !== "isNull" && op !== "isNotNull";

/** 条件に使える列。新しい Hub の、ここが知らない型と演算子は出さない。 */
export function filterChoices(
  list: DatasetList,
): { field: DatasetField; ops: string[] }[] {
  return list.page.filters.flatMap((rule) => {
    const field = list.columns.find((column) => column.name === rule.column);
    const ops = rule.ops.filter((op) => op in opTexts);
    return field && TYPES.includes(field.type) && ops.length
      ? [{ field, ops }]
      : [];
  });
}

export function sortText(sort: DatasetList["page"]["sorts"][number]): string {
  return sort
    .map(({ column, direction }) => {
      const order =
        direction === "asc"
          ? "昇順"
          : direction === "desc"
            ? "降順"
            : direction;
      return `${column}（${order}）`;
    })
    .join("、");
}

/** 画面の欄。`text` は入力のまま（時刻は表と同じ地方時、bool は `true`・`false`）。 */
export interface ConditionInput {
  text: string;
  isNull: boolean;
}
export interface FilterInput extends ConditionInput {
  column: string;
  op: string;
}
export interface QueryInput {
  /** 引数の名前ごと。 */
  args: Record<string, ConditionInput>;
  filters: FilterInput[];
  sort: number;
}

export function emptyInput(list: DatasetList): QueryInput {
  return {
    args: Object.fromEntries(
      list.args.map((arg) => [
        arg.name,
        { text: arg.type === "bool" ? "false" : "", isNull: false },
      ]),
    ),
    filters: [],
    sort: 0,
  };
}

export function newFilter(
  choice: ReturnType<typeof filterChoices>[number],
): FilterInput {
  return {
    column: choice.field.name,
    op: choice.ops[0],
    text: choice.field.type === "bool" ? "true" : "",
    isNull: false,
  };
}

/** server へ送る値。型に読めるかは server が見る。欄が埋まっていなければ undefined。 */
export function valueText(type: string, text: string): string | undefined {
  // 空の文字列も、前後の空白も、文字列の値。
  if (type === "string") return text;
  const trimmed = text.trim();
  if (!trimmed) return undefined;
  return type === "timestamp" ? utcText(trimmed) : trimmed;
}

export const TIME_EXAMPLE = "2026-12-31 09:05:00";
const LOCAL_TIME =
  /^(\d{4})[-/](\d{1,2})[-/](\d{1,2})(?:[ T](\d{1,2}):(\d{2})(?::(\d{2})(\.\d{1,6})?)?)?$/;

/**
 * この PC の地方時を、同じ時の UTC にする。時刻を略すと 0 時。小数秒は DB と同じ
 * 6 桁までそのまま（`Date` を通すと 3 桁に減る）。無い日付なら undefined。
 */
function utcText(text: string): string | undefined {
  const match = LOCAL_TIME.exec(text);
  if (!match) return undefined;
  const [year, month, day, hour, minute, second] = match
    .slice(1, 7)
    .map((part) => Number(part ?? 0));
  const at = new Date(year, month - 1, day, hour, minute, second);
  // 2 月 30 日などは、別の日に送られる。
  const same =
    at.getFullYear() === year &&
    at.getMonth() === month - 1 &&
    at.getDate() === day &&
    at.getHours() === hour &&
    at.getMinutes() === minute &&
    at.getSeconds() === second;
  return same
    ? `${at.toISOString().slice(0, 19)}${match[7] ?? ""}Z`
    : undefined;
}

export function buildQuery(
  list: DatasetList,
  input: QueryInput,
): { query: DatasetQuery } | { missing: string; type: string } {
  const typeOf = (fields: DatasetField[], name: string) =>
    fields.find((field) => field.name === name)?.type ?? "string";
  const args: DatasetQuery["args"] = [];
  for (const { name, type } of list.args) {
    const given = input.args[name];
    const value = given.isNull ? null : valueText(type, given.text);
    if (value === undefined) return { missing: name, type };
    args.push({ name, value });
  }
  const filters: DatasetQuery["filters"] = [];
  for (const { column, op, text } of input.filters) {
    const type = typeOf(list.columns, column);
    const value = opTakesValue(op) ? valueText(type, text) : null;
    if (value === undefined) return { missing: column, type };
    filters.push({ column, op, value });
  }
  const { hubId, key, name, contractVersion } = list;
  return {
    query: {
      hubId,
      key,
      name,
      contractVersion,
      args,
      filters,
      sort: input.sort,
    },
  };
}

const two = (n: number) => String(n).padStart(2, "0");

/** 表の値。時刻は、CSV と同じくこの PC の地方時で、小数秒は DB の桁。 */
export function cellText(type: string, value: string): string {
  if (type !== "timestamp") return value;
  const at = new Date(value);
  if (Number.isNaN(at.getTime())) return value;
  const fraction = /\.\d+/.exec(value)?.[0] ?? "";
  const day = `${String(at.getFullYear()).padStart(4, "0")}-${two(at.getMonth() + 1)}-${two(at.getDate())}`;
  return `${day} ${two(at.getHours())}:${two(at.getMinutes())}:${two(at.getSeconds())}${fraction}`;
}

/** Hub の ID は大文字と小文字を分けない（server と同じ）。 */
export function isOtherHub(shown: string, connected?: string): boolean {
  return (
    connected !== undefined && connected.toLowerCase() !== shown.toLowerCase()
  );
}

export interface DatasetIssue {
  text: string;
  /** 出している一覧をどうするか。`again` は先頭から、`list` は選び直し、`names` は名前から。 */
  then?: "again" | "list" | "names";
  /** `again` のときの件数。無ければ既定。 */
  pageSize?: number;
}

const settled: Record<string, DatasetIssue> = {
  noKey: {
    text: "Hub の DB 操作専用キーが登録されていません。server を動かす端末の Editor で登録してください。",
    then: "names",
  },
  otherHub: {
    text: "Hub が替わりました。一覧を読み直してください。",
    then: "names",
  },
  keyChanged: {
    text: "DB 操作専用キーが替わりました。一覧を読み直してください。",
    then: "names",
  },
  refused: {
    text: "Hub が、この鍵で読むことを断りました。Hub の管理画面で、鍵に Dataset の schema と rows の権限があるか確かめてください。",
  },
  unsupported: {
    text: "この Hub は、DB の一覧（Dataset）に対応していません。",
  },
  notAList: {
    text: "この Dataset は、一覧用（page）ではないので表示できません。",
  },
  changed: {
    text: "Hub の管理者が、この Dataset の定義を変えました。選び直してください。",
    then: "list",
  },
  expired: {
    text: "続きの位置を Hub が忘れました（5 分まで）。先頭から読み直してください。",
    then: "again",
  },
  unreachable: { text: "Hub から答えがありません。接続を確かめてください。" },
  protocol: { text: "Hub の答えか定義を読み取れません。" },
  exporting: {
    text: "前に始めた CSV の書き出しが終わっていません。終わってから、もう一度押してください。",
  },
};
const hubTexts: Record<string, string> = {
  busy: "Hub が混んでいます。少し待ってから、もう一度読んでください。",
  timeout:
    "DB の答えが時間内にありませんでした。条件で絞ってから、もう一度読んでください。",
  reflection_pending:
    "Hub の設定の反映が終わっていません。少し待ってから、もう一度読んでください。",
};

const textOf = (error: object, key: string) =>
  key in error ? String((error as Record<string, unknown>)[key]) : "";

export function datasetIssue(error: unknown): DatasetIssue {
  if (error === "unauthorized" || error === "forbidden")
    return {
      text: "CSV に書き出せるのは管理者だけです。管理者でログインしてください。",
    };
  const refused = serverSettingsRefusedText(error);
  if (refused) return { text: refused };
  if (typeof error !== "object" || error === null)
    return { text: `読めません（${String(error)}）。` };
  const kind = textOf(error, "kind");
  if (kind in settled) return settled[kind];
  switch (kind) {
    case "condition":
      return {
        text: `「${textOf(error, "name")}」の値が、列の型に合わないか、使えない条件です。`,
      };
    case "tooLarge": {
      const size = (error as { pageSize: number | null }).pageSize;
      return size === null
        ? {
            text: "1 件だけでも Hub の答えの上限（4 MiB）を超えるので、読めない行があります。条件で除いてください。",
          }
        : {
            text: `Hub の答えの上限（4 MiB）を超えました。${size} 件ずつにすると、先頭から読み直せます。`,
            then: "again",
            pageSize: size,
          };
    }
    case "hub": {
      const code = textOf(error, "code");
      return { text: hubTexts[code] ?? `Hub が断りました（${code}）。` };
    }
    case "file":
      return {
        text: `ファイルに書けません（${textOf(error, "reason")}）。保存先を確かめてください。`,
      };
  }
  const code = textOf(error, "code");
  switch (code) {
    case "no_answer":
      return { text: "server から答えがありません。" };
    case "server_stopped":
      return { text: "server は停止しました。" };
    case "not_embedded":
      return { text: "この端末は server を動かしていません。" };
    default:
      return { text: `読めません（${code || kind || "理由は不明"}）。` };
  }
}
