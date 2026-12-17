/**
 * 共有の端末の承認の申し込みの画面（段階 3 A4、server と端末の接続の設計 §5.3・
 * §5.4.5・§5.4.7）の文と、申し込みの操作の順序の守り。
 *
 * - 番号は、server がまだ番号を出せない間（明かし待ち `awaiting_reveal`）は出さない。
 *   server の画面にも同じ番号が出せる状態（`awaiting_approval`・`approved`）で、
 *   端末の利用者がまだ一致を押していないときだけ、番号と問いと「一致」を出す。
 * - 一致・中止は画面に出した申し込みの `attempt` を渡す。host は差し替わった申し込みに
 *   効かせない（`pairing_unknown`、#529）。読み直しの答えが別の `attempt` なら、
 *   画面の申し込みは差し替わったとして一致・中止を出さない（新しい番号に付け替えない）。
 * - 窓を閉じるたびに世代を進め、閉じる前に始めた操作・読み直しの答えは開き直した
 *   画面に書き戻さない（#530 オーナー）。古い読み直しの答えで、後に始めた操作の
 *   答えを上書きしない（要求を始めた順の番号で守る）。
 */
import {
  formatPairingNumber,
  MAX_TERMINAL_NAME_CHARS,
  shortId,
  type PairingCancelOutcome,
  type PairingHost,
  type PairingServerState,
  type PairingView,
} from "./server-status";
import {
  serverSettingsRefusedText,
  type Recovery,
} from "./settings-permission";

/** 読み直しの間隔（host の `state` は server の状態を読み、届いた登録を保存する）。 */
export const PAIRING_POLL_MS = 1000;

/** 画面に出している申し込みと、それを読んだ時刻（残りの秒を画面の時計で数え直す）。 */
export interface ShownRequest {
  view: PairingView;
  readAtMs: number;
}

/** 画面の段階。 */
export type RequestStage =
  /** server がまだ番号を出せない（明かし待ち）。見比べられない。 */
  | "revealing"
  /** 両方の画面で番号を見比べられる。 */
  | "comparing"
  /** 端末の時計で 2 分を過ぎた（host の読み直しで `failed` になるまで）。 */
  | "expired"
  /** 一致を押した。server の承認を待つ。 */
  | "confirmed"
  | "registered"
  | "failed";

/** 読んだ時刻から数えた、今の残りの秒（0 未満にしない）。 */
export function requestSecondsLeft(shown: ShownRequest, nowMs: number): number {
  const passed = Math.floor(Math.max(0, nowMs - shown.readAtMs) / 1000);
  return Math.max(0, shown.view.secondsLeft - passed);
}

/** server が番号を出せる状態（明かしが届き、承認の前後で申し込みが開いている）。 */
function serverShowsNumber(state: PairingServerState): boolean {
  return state === "awaiting_approval" || state === "approved";
}

export function requestStage(
  view: PairingView,
  secondsLeft: number,
): RequestStage {
  switch (view.phase) {
    case "registered":
      return "registered";
    case "failed":
      return "failed";
    case "confirmed":
      return secondsLeft > 0 ? "confirmed" : "expired";
    case "comparing":
      if (secondsLeft <= 0) return "expired";
      return serverShowsNumber(view.serverState) && /^\d{6}$/.test(view.number)
        ? "comparing"
        : "revealing";
  }
}

/** 番号を出し、一致を押せるか（両方の画面で見比べられるときだけ）。 */
export function canCompare(view: PairingView, secondsLeft: number): boolean {
  return requestStage(view, secondsLeft) === "comparing";
}

/** 中止を押せるか（申し込みが続いている間）。 */
export function canCancelRequest(view: PairingView): boolean {
  return view.phase === "comparing" || view.phase === "confirmed";
}

/** 画面に出す番号（「123 456」）。見比べられないときは null。 */
export function requestNumberShown(
  view: PairingView,
  secondsLeft: number,
): string | null {
  return canCompare(view, secondsLeft)
    ? formatPairingNumber(view.number)
    : null;
}

/** 一致の問い（§5.3: 番号を見比べずに押させない）。 */
export const REQUEST_QUESTION = "server の画面の番号と同じですか";

/** 残りの秒の文（「残り 1:05」）。 */
export function requestLeftText(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = String(seconds % 60).padStart(2, "0");
  return `残り ${m}:${s}`;
}

/** server の側の状態（小さく出すだけ、§5.4.7）。 */
export function serverStateText(state: PairingServerState): string {
  switch (state) {
    case "awaiting_reveal":
      return "server: 番号の準備中";
    case "awaiting_approval":
      return "server: 承認待ち";
    case "approved":
      return "server: 承認済み";
    case "registered":
      return "server: 登録済み";
    case "refused":
      return "server: 拒否";
    case "expired":
      return "server: 時間切れ";
    case "cancelled":
      return "server: 中止";
    case "mismatch":
      return "server: 照合の不一致";
    case "superseded":
      return "server: 差し替え";
    case "failed":
      return "server: 失敗";
  }
}

function errorCode(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "code" in error)
    return String((error as { code: unknown }).code);
  return "";
}

function errorField(error: unknown, field: string): unknown {
  return error && typeof error === "object" && field in error
    ? (error as Record<string, unknown>)[field]
    : undefined;
}

/** 登録された端末の id の短い形（失効の案内に添える）。 */
function terminalOf(error: unknown): string | null {
  const id = errorField(error, "terminalId");
  return typeof id === "string" ? shortId(id) : null;
}

/** 申し込み直しの添え書き（新しい番号になる）。 */
const AGAIN = "申し込み直すと新しい番号になります。";

/**
 * 申し込みの誤り・終わった理由の文。`serverState` は終わったときの server の状態
 * （`pairing_unknown` の中止と差し替えを分ける）。開始の誤りにも使う。
 */
export function requestErrorText(
  error: unknown,
  serverState?: PairingServerState,
): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code = errorCode(error);
  const terminal = terminalOf(error);
  switch (code) {
    case "pairing_refused":
      return `server の運用者が申し込みを拒否しました。${AGAIN}`;
    case "pairing_expired":
      return terminal
        ? `2 分を過ぎてから登録が届いたため、保存しませんでした。server で端末 ${terminal} を失効してから申し込み直してください。`
        : `時間切れです（2 分）。${AGAIN}`;
    case "pairing_mismatch":
      return `server が受けた値がこの端末の送ったものと合いません（間に別の機器がある可能性があります）。何も保存していません。接続先を確かめて申し込み直してください。`;
    case "pairing_unknown":
      if (serverState === "superseded")
        return `同じ接続元からの新しい申し込みに差し替わり、この申し込みは終わりました。${AGAIN}`;
      if (serverState === "cancelled")
        return `server の側でこの申し込みが中止されました。${AGAIN}`;
      return `この申し込みはもうありません（差し替わったか、中止されました）。${AGAIN}`;
    case "pairing_not_permitted": {
      const revoke = terminal
        ? `server で端末 ${terminal} を失効してください。`
        : "";
      // 例外（この端末の管理者の確認）の前提がなくなった。申し込み直さなくてよい。
      if (errorField(error, "message") === "recovery_server_answers")
        return `申し込みの途中で元の接続が戻ったため、登録を保存しませんでした。${revoke}元の接続のまま、管理者でログインしてください（ログインできないときは、アプリを起動し直してください）。`;
      if (errorField(error, "message") === "recovery_unclear")
        return `元の接続が壊れているのかを確かめられなくなったため、登録を保存しませんでした。${revoke}server の状態を確かめてから申し込み直してください。`;
      return `申し込みの途中でログインの状態が変わったため、登録を保存しませんでした。${revoke}${AGAIN}`;
    }
    case "pairing_locked": {
      const secs = errorField(error, "retryAfterSecs");
      const wait =
        typeof secs === "number" && secs > 0 ? `（あと約 ${secs} 秒）` : "";
      return `拒否・時間切れが続いたため、server はこの端末からの申し込みを少しの間受け付けません${wait}。時間をおいて申し込み直してください。`;
    }
    case "pairing_busy":
      return "server が受け付けている申し込みが多すぎます。少し待って申し込み直してください。";
    case "pairing_protocol":
      return "server の答えが手順と違います。何も保存していません（本物の server でない可能性があります）。接続先を確かめてください。";
    case "pairing_cleanup_pending":
      return "前回の登録の片付けが済んでいません。もう一度試すか、アプリを起動し直してください。";
    case "already_registered":
      return "この端末はこの server に登録済みで、鍵が受け付けられています。登録し直すときは、先に server の端末でこの端末を失効させてください。";
    case "certificate_mismatch":
      return `接続先の証明書が申し込みの途中で替わりました。何も保存していません。接続先を確かめて申し込み直してください。`;
    case "unreachable":
    case "timeout":
      return "server に届きません。URL・網・防火壁を確かめてください。";
    case "storage_failed":
      return terminal
        ? `server には端末 ${terminal} で登録されましたが、この端末に鍵か設定を保存できませんでした。server で端末 ${terminal} を失効してから申し込み直してください。`
        : "この端末の置き場に保存できませんでした。";
    case "invalid_setting":
      return "接続先の URL は https://<IP アドレス>:<ポート> で入れてください（平文の http:// は、この計算機の server にだけ使えます）。";
    case "invalid_request":
      return `端末の名前は 1〜${MAX_TERMINAL_NAME_CHARS} 文字で、改行などの制御文字を含めないでください。`;
    case "wrong_service":
      return "接続先の server が申し込みの途中で替わりました。何も保存していません。";
    case "not_embedded":
    case "server_stopped":
      return "この端末では申し込めません（接続の仕組みが動いていません）。";
    case "editorOnly":
      return "申し込みは Editor でだけできます。";
    default:
      return `申し込めませんでした（${code || String(error)}）。`;
  }
}

/** 続いている申し込みの読み直しの誤り（読み直しは続ける）。 */
export function requestHiccupText(error: { code: string }): string {
  return error.code === "unreachable" || error.code === "timeout"
    ? "server に届きません。読み直しを続けています。"
    : `server の状態を読めません（${error.code}）。読み直しを続けています。`;
}

/** 段階ごとの主な文。 */
export function requestStageText(
  view: PairingView,
  stage: RequestStage,
): string {
  switch (stage) {
    case "revealing":
      return "server に申し込みました。server の画面に番号が出る準備をしています（まだ見比べられません）。";
    case "comparing":
      return "server の画面に同じ番号が出ているか確かめてください。";
    case "expired":
      return `時間切れです（2 分）。${AGAIN}`;
    case "confirmed":
      return "server の承認を待っています。";
    case "registered":
      return registeredText(view.terminalId);
    case "failed":
      return requestErrorText(view.error ?? "", view.serverState);
  }
}

/** 登録できた（鍵と設定の保存まで済んだ）ときの文（§5.4.5 の 8）。 */
export function registeredText(terminalId: string | undefined): string {
  const id = terminalId ? `（端末の id ${shortId(terminalId)}）` : "";
  return `登録しました${id}。アプリを起動し直すと接続します。`;
}

/** 前回の起動で保存の途中で止まった登録（§5.4.5 の 6）。 */
export function unfinishedText(terminalId: string): string {
  return `前回の登録は完了していません。server で端末 ${shortId(terminalId)} を失効してください。`;
}

/** 申し込みの入力の検査（host も同じ規則で検査する）。 */
export function requestInputIssue(url: string, name: string): string | null {
  if (!url.trim())
    return "接続先の URL を入れるか、見つかった server を選んでください。";
  const trimmed = name.trim();
  if (!trimmed)
    return "この端末の名前を入れてください（server の画面と記録に出ます）。";
  if ([...trimmed].length > MAX_TERMINAL_NAME_CHARS)
    return `端末の名前は ${MAX_TERMINAL_NAME_CHARS} 文字までにしてください。`;
  return null;
}

/** 画面の状態。 */
export interface RequestState {
  /** 申し込み（接続と server への申し込み）の途中。 */
  starting: boolean;
  /** 一致・中止の途中。 */
  acting: boolean;
  shown: ShownRequest | null;
  /** 画面の申し込みが差し替わった（一致・中止はもう効かない）。 */
  replaced: boolean;
  /** この画面で中止した。 */
  cancelled: boolean;
  /** 開始・操作の誤りの文。 */
  issue: string | null;
  /** 前回の起動で保存の途中で止まった登録の端末の id。 */
  unfinished: string | null;
}

const EMPTY: RequestState = {
  starting: false,
  acting: false,
  shown: null,
  replaced: false,
  cancelled: false,
  issue: null,
  unfinished: null,
};

/** 読み直しを続けるか（申し込みが続いていて、差し替わっていない）。 */
export function needsPolling(state: RequestState): boolean {
  return (
    state.shown !== null &&
    !state.replaced &&
    canCancelRequest(state.shown.view)
  );
}

/**
 * 接続の設定の手での保存を止めるか（#532 Codex）: 申し込み・一致・中止の途中と、
 * 画面の申し込みが続いている間。登録（鍵と設定の保存）はこの間に host で起きるので、
 * 読んだ時点の下書きを保存させない。登録できた後は、親が設定を読み直す間
 * （読込み中）に止める。
 */
export function requestHoldsSave(state: RequestState | null): boolean {
  if (!state) return false;
  return state.starting || state.acting || needsPolling(state);
}

export const SAVE_HELD_TEXT =
  "承認の申し込みの間は、接続先の変更と保存はできません。登録できるか、中止してからにしてください。";

/**
 * 申し込みの操作と、答えの書き戻しの守り。画面（Svelte）はこれの状態を写すだけ。
 */
export class PairingRequest {
  #state: RequestState = { ...EMPTY };
  /** 窓の世代。開く・閉じるで進み、前の世代の答えは捨てる。 */
  #window = 0;
  /** 要求を始めた順の番号と、画面に書いた答えの番号。 */
  #seq = 0;
  #applied = 0;
  #polling = false;
  /** 登録を知らせた申し込み（1 回だけ知らせる）。 */
  #reported = 0;
  /**
   * 答えを待っている画面の中止がある（#532 オーナー）。閉じるときは同じ中止を
   * もう一度送らない（2 回目は登録済みを取りこぼす）。その答えは中止の側が扱う。
   * 値は中止している申し込みの `attempt`。
   */
  #cancelling: number | null = null;

  constructor(
    private readonly host: PairingHost,
    private readonly changed: (state: RequestState) => void,
    private readonly onregistered: () => void = () => {},
    private readonly clock: () => number = () => Date.now(),
  ) {}

  get state(): RequestState {
    return this.#state;
  }

  #set(next: Partial<RequestState>) {
    this.#state = { ...this.#state, ...next };
    this.changed(this.#state);
  }

  /** 窓を開いた: 前回の起動で止まった登録を読む（続く申し込みは画面に出さない）。 */
  async open(): Promise<void> {
    const win = ++this.#window;
    this.#state = { ...EMPTY };
    this.changed(this.#state);
    try {
      const snapshot = await this.host.state();
      if (win !== this.#window) return;
      this.#set({ unfinished: snapshot.unfinished ?? null });
    } catch {
      // 読めなければ案内しない（申し込みの操作は使える）。
    }
  }

  /**
   * 窓を閉じた: 読み直しを止め、続く申し込みを中止する（読み直しが無いと登録を
   * 保存できない）。閉じる前に始めた操作の答えは、開き直した画面に書かない。
   */
  close(): void {
    const shown = this.#state.shown;
    this.#window += 1;
    this.#applied = ++this.#seq;
    if (
      shown &&
      this.#cancelling !== shown.view.attempt &&
      !this.#state.replaced &&
      canCancelRequest(shown.view)
    )
      this.host
        .cancel(shown.view.attempt)
        .then((ended) => {
          // 閉じる前に登録が保存されていた: 答えは画面に書かず、保存した設定を
          // 読み直させる（開き直した画面が保存済みを示す）。
          if (ended.outcome === "registered") this.onregistered();
        })
        .catch(() => {});
    this.#state = { ...EMPTY };
    this.#polling = false;
    this.changed(this.#state);
  }

  /** 答えを画面に書く（後に始めた要求の答えが先に書かれていれば捨てる）。 */
  #apply(view: PairingView, seq: number, fresh: boolean) {
    if (seq < this.#applied) return;
    this.#applied = seq;
    const shown = this.#state.shown;
    if (!fresh && (!shown || shown.view.attempt !== view.attempt)) {
      // 画面の申し込みではない（差し替わった）。新しい番号に付け替えない。
      if (shown) this.#set({ replaced: true });
      return;
    }
    this.#set({ shown: { view, readAtMs: this.clock() } });
    if (view.phase === "registered" && this.#reported !== view.attempt) {
      this.#reported = view.attempt;
      this.onregistered();
    }
  }

  async start(url: string, name: string, recovery?: Recovery): Promise<void> {
    if (this.#state.starting) return;
    const issue = requestInputIssue(url, name);
    if (issue) {
      this.#set({ issue });
      return;
    }
    const win = this.#window;
    const seq = ++this.#seq;
    // 前の申し込みの答えはもう書かない。
    this.#applied = seq;
    this.#set({
      starting: true,
      shown: null,
      replaced: false,
      cancelled: false,
      issue: null,
    });
    try {
      const view = await this.host.start(url.trim(), name.trim(), recovery);
      if (win !== this.#window) {
        // 閉じた後に始まった申し込みは中止する（読み直す画面が無い）。
        this.host.cancel(view.attempt).catch(() => {});
        return;
      }
      this.#apply(view, seq, true);
    } catch (error) {
      if (win !== this.#window || seq < this.#applied) return;
      this.#set({ issue: requestErrorText(error) });
    } finally {
      if (win === this.#window) this.#set({ starting: false });
    }
  }

  /**
   * 読み直し（一定間隔）。読み直し・一致・中止の途中なら始めない（操作の答えを、
   * 操作と並んで読んだ古い状態で上書きしない）。
   */
  async poll(): Promise<void> {
    if (this.#polling || this.#state.acting || !needsPolling(this.#state))
      return;
    const win = this.#window;
    const seq = ++this.#seq;
    this.#polling = true;
    try {
      const snapshot = await this.host.state();
      if (win !== this.#window) return;
      if (snapshot.unfinished !== undefined)
        this.#set({ unfinished: snapshot.unfinished });
      if (snapshot.pairing) this.#apply(snapshot.pairing, seq, false);
      else if (seq >= this.#applied && this.#state.shown) {
        this.#applied = seq;
        this.#set({ replaced: true });
      }
    } catch {
      // 次の読み直しで試す。
    } finally {
      if (win === this.#window) this.#polling = false;
    }
  }

  /** 画面の申し込みで「server の画面と一致」。 */
  async confirm(): Promise<void> {
    const shown = this.#state.shown;
    if (!shown || this.#state.acting || this.#state.replaced) return;
    if (!canCompare(shown.view, requestSecondsLeft(shown, this.clock())))
      return;
    await this.#act(shown.view.attempt, async (seq, late) => {
      const view = await this.host.confirm(shown.view.attempt);
      late.registered = view.phase === "registered";
      return () => this.#apply(view, seq, false);
    });
  }

  /** 画面の申し込みの中止。 */
  async cancel(): Promise<void> {
    const shown = this.#state.shown;
    if (!shown || this.#state.acting || this.#state.replaced) return;
    if (!canCancelRequest(shown.view)) return;
    await this.#act(shown.view.attempt, async (seq, late) => {
      let ended: PairingCancelOutcome;
      this.#cancelling = shown.view.attempt;
      try {
        ended = await this.host.cancel(shown.view.attempt);
      } finally {
        if (this.#cancelling === shown.view.attempt) this.#cancelling = null;
      }
      late.registered = ended.outcome === "registered";
      if (ended.outcome === "registered") {
        // 先に走っていた読み直しが登録を保存していた: 中止ではなく登録済み。
        const { outcome: _, ...view } = ended;
        return () => this.#apply(view, seq, false);
      }
      return () => {
        if (seq < this.#applied) return;
        this.#applied = seq;
        this.#set({ shown: null, cancelled: true });
      };
    });
  }

  async #act(
    attempt: number,
    run: (seq: number, late: { registered: boolean }) => Promise<() => void>,
  ): Promise<void> {
    const late = { registered: false };
    const win = this.#window;
    const seq = ++this.#seq;
    this.#set({ acting: true, issue: null });
    try {
      const done = await run(seq, late);
      if (win !== this.#window) {
        // 閉じた後の答え: 画面には書かない。登録が保存されていたなら、保存した
        // 設定だけを読み直させる（開き直した画面の設定の読みが保存より先でも）。
        if (late.registered) this.onregistered();
        return;
      }
      done();
    } catch (error) {
      if (win !== this.#window || seq < this.#applied) return;
      if (errorCode(error) === "pairing_unknown") {
        // 画面の申し込みは差し替わった（host は何も変えていない）。
        if (this.#state.shown?.view.attempt === attempt)
          this.#set({ replaced: true });
        return;
      }
      this.#set({ issue: requestErrorText(error) });
    } finally {
      if (win === this.#window) this.#set({ acting: false });
    }
  }
}

/** 差し替わったときの文。 */
export const REPLACED_TEXT = `この申し込みは差し替わりました（別の申し込みが始まったか、終わっています）。一致・中止は効きません。${AGAIN}`;

/** この画面で中止したときの文。 */
export const CANCELLED_TEXT = `中止しました。${AGAIN}`;
