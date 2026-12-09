/**
 * 段階 2 D2: 共有の端末が LAN の server を探し、登録の画面に候補として出す
 * （docs/design/runtime/scada-server-terminal-connection.md §4.4）。Tauri の
 * `server_discover_start`・`server_discover_list`・`server_discover_stop`（Editor だけ）
 * の形と、候補の印・文を決める純関数。
 *
 * 見つけた答えは信じない: 候補は URL の欄を埋める手助けだけで、選んでも serviceId・
 * 指紋は埋めない。登録は、その URL への承認の申し込みで、両方の画面の番号の照合と
 * server の承認・端末の一致で決まる（段階 3、§5.4）。
 */

import type { ConnectionSetting, Invoke } from "./server-status";

/** 候補（Rust の `Candidate`）。TXT の値は届いたまま。 */
export interface DiscoveryCandidate {
  /** インスタンスの完全な名前。 */
  instance: string;
  name?: string | null;
  serviceId?: string | null;
  version?: string | null;
  proto?: string | null;
  /** この版が話す `proto` で、serviceId がある。 */
  supported: boolean;
  port: number;
  /** 良い順（端末の口と同じサブネット → IPv4 → リンクローカルは最後）。 */
  addresses: string[];
  /** `https://<最良のアドレス>:<ポート>`。URL に入れられるアドレスが無ければ null。 */
  url?: string | null;
  /** 同じ serviceId が別のインスタンス・ホストで同時に見える。 */
  duplicate: boolean;
}

export type DiscoveryState =
  "browsing" | "public_only" | "unknown_network" | "failed" | "stopped";

export interface DiscoverySnapshot {
  /** 探索の番号。開始のたびに host が新しく振り、一覧・停止はこの番号で結ぶ。 */
  session: number;
  state: DiscoveryState;
  interfaces?: number;
  message?: string;
  candidates: DiscoveryCandidate[];
}

/** 探索の窓口（Editor だけ）。 */
export interface DiscoveryHost {
  /** 探し始める（探し直す）。新しい番号と最初の答えを返す。 */
  start(): Promise<DiscoverySnapshot>;
  /** 番号の探索の今の状態と候補（古い番号は止まった答え）。尋ねるのが止まると探索は自分で止まる。 */
  list(session: number): Promise<DiscoverySnapshot>;
  /** 番号の探索を止める。新しい番号の探索は止めない。 */
  stop(session: number): Promise<void>;
}

export function createDiscoveryHost(invoke: Invoke): DiscoveryHost {
  return {
    start: () => invoke<DiscoverySnapshot>("server_discover_start"),
    list: (session) =>
      invoke<DiscoverySnapshot>("server_discover_list", { session }),
    stop: async (session) => {
      await invoke("server_discover_stop", { session });
    },
  };
}

/** 画面が候補を読み直す間隔。 */
export const DISCOVERY_POLL_MS = 1000;

/** 候補が 0 件のとき、または探さないときの文。探していて候補があれば null。 */
export function discoveryStateText(
  snapshot: DiscoverySnapshot | null,
  issue: string | null,
): string | null {
  if (issue) return `探せません（${issue}）。URL を手で入れてください。`;
  if (!snapshot) return "探し始めています…";
  switch (snapshot.state) {
    case "browsing":
      return snapshot.candidates.length === 0
        ? "見つかりません。同じ網か、防火壁を確かめるか、URL を手で入れてください。"
        : null;
    case "public_only":
      return "パブリックの網では探しません。URL を手で入れてください。";
    case "unknown_network":
      return "網の種類が分からないので探しません。URL を手で入れてください。";
    case "failed":
      return `探せません${snapshot.message ? `（${snapshot.message}）` : ""}。URL を手で入れてください。`;
    case "stopped":
      return "探していません。「探し直す」で探します。";
  }
}

/** 保存済みの接続先と比べた印。 */
export interface CandidateMarks {
  /** 保存済みの接続先と同じ serviceId。 */
  registered: boolean;
  /** 登録済みで URL が変わっているとき、保存済みの URL（自動で書き換えない）。 */
  savedUrl: string | null;
}

function sameUrl(a: string, b: string): boolean {
  const norm = (u: string) => u.trim().replace(/\/+$/, "").toLowerCase();
  return norm(a) === norm(b);
}

export function candidateMarks(
  candidate: DiscoveryCandidate,
  saved: ConnectionSetting | undefined,
): CandidateMarks {
  if (saved?.mode !== "shared" || !candidate.serviceId)
    return { registered: false, savedUrl: null };
  const registered =
    candidate.serviceId.trim().toLowerCase() ===
    saved.serviceId.trim().toLowerCase();
  const changed =
    registered && !!candidate.url && !sameUrl(candidate.url, saved.url);
  return { registered, savedUrl: changed ? saved.url : null };
}

/** 候補の見出し: TXT の名前（無ければインスタンスの名前）。 */
export function candidateTitle(candidate: DiscoveryCandidate): string {
  const name = candidate.name?.trim();
  if (name) return name;
  return candidate.instance.replace(/\._scada-server\._tcp\.local\.?$/, "");
}

/** 対応していない候補の文（proto が分からない・serviceId が無い）。 */
export function unsupportedText(candidate: DiscoveryCandidate): string | null {
  if (candidate.supported) return null;
  if (!candidate.serviceId) return "対応していない版（serviceId がありません）";
  return `対応していない版（proto ${candidate.proto ?? "なし"}）`;
}
