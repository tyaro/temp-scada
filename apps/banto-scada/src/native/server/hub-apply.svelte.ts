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
  #host: HubApplyHost;
  #reads = 0;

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

  ask(): void {
    if (this.busy || !this.view) return;
    this.result = null;
    this.confirming = true;
  }

  cancel(): void {
    this.confirming = false;
  }

  async confirm(): Promise<void> {
    if (!this.confirming || this.busy) return;
    this.confirming = false;
    this.busy = true;
    this.#reads++;
    try {
      const view = await this.#host.apply();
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
