/**
 * Hub の接続の窓の「運用に適用」の状態（PR-E2）。窓の中の欄
 * （HubApplySection）と、窓の外に置く確認の小窓（HubApplyConfirm）が同じ
 * ものを見る。小窓は header の中に置かない（重なりの順で隠れないように）。
 */
import {
  hubApplyReasonText,
  hubAppliedText,
  type HubApplyHost,
  type HubApplyView,
} from "./hub-apply";

export class HubApplyState {
  /** 読めた差。server を持たない端末や読めないときは null（欄を出さない）。 */
  view = $state.raw<HubApplyView | null>(null);
  confirming = $state(false);
  busy = $state(false);
  /** 直前の適用の結果。 */
  result = $state.raw<{ ok: boolean; text: string } | null>(null);
  /**
   * Hub への接続を試している間（試し終えて記録を読み直すまで）。この間は
   * 適用できない: 試す接続が記録を保存し直すため（#521 Codex）。
   */
  connecting = $state(false);
  #host: HubApplyHost;
  #reads = 0;
  #connects = 0;
  /**
   * 確認を開いた時点の表示。小窓の本文と、命令に添える印（savedToken）は
   * この 1 つの値から出す。開いている間に view が読み直されても替えない
   * （#521 オーナー）。
   */
  pinned = $state.raw<HubApplyView | null>(null);

  constructor(host: HubApplyHost) {
    this.#host = host;
  }

  async refresh(): Promise<void> {
    const read = ++this.#reads;
    try {
      const view = await this.#host.applied();
      if (read === this.#reads) this.view = view;
    } catch {
      if (read === this.#reads) this.view = null;
    }
  }

  /** 接続を試し始める。開いている確認は送らずに閉じる。 */
  beginConnect(): void {
    this.#connects++;
    this.connecting = true;
    this.confirming = false;
    this.pinned = null;
  }

  /** 接続を試し終えた。記録を読み直してから適用できるようにする。 */
  async endConnect(): Promise<void> {
    try {
      await this.refresh();
    } finally {
      if (--this.#connects <= 0) this.connecting = false;
    }
  }

  ask(): void {
    if (this.busy || this.connecting || !this.view?.savedToken) return;
    this.result = null;
    this.pinned = this.view;
    this.confirming = true;
  }

  cancel(): void {
    this.confirming = false;
  }

  async confirm(): Promise<void> {
    const token = this.pinned?.savedToken;
    if (!this.confirming || this.busy || this.connecting || !token) return;
    this.confirming = false;
    this.busy = true;
    this.#reads++;
    try {
      const view = await this.#host.apply(token);
      this.view = view;
      this.result = { ok: true, text: hubAppliedText(view) };
    } catch (reason) {
      this.result = { ok: false, text: hubApplyReasonText(reason) };
      await this.refresh();
    } finally {
      this.busy = false;
    }
  }
}
