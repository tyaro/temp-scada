import {
  createGateRecheck,
  followProvisionalGate,
  provisionalGateView,
  type ProvisionalGatePort,
  type ProvisionalGateView,
} from "./provisional-gate";
import type { ProvisionalGateStatus } from "./server-alarm-feed";

export interface GateRecheckShown {
  readonly busy: boolean;
  readonly text: string | null;
  readonly failed: boolean;
}

/**
 * 窓ごとの暫定 Engine の扱い（#480 P6b-5b）。gate の口を見張り、「確かめ直す」の
 * 状態を持つ。部品の初期化中（`$effect` を張れる所）で作ること。
 */
export function createProvisionalGateState(
  port: () => ProvisionalGatePort | undefined,
) {
  let status = $state.raw<ProvisionalGateStatus | null>(null);
  let recheckShown = $state.raw<GateRecheckShown>({
    busy: false,
    text: null,
    failed: false,
  });
  const view = $derived(provisionalGateView(status));
  const recheck = createGateRecheck({
    port,
    adopt: (next) => (status = next),
    shown: (next) => (recheckShown = next),
  });
  $effect(() => {
    const current = port();
    if (!current) return;
    const stop = followProvisionalGate(current, (next) => {
      recheck.heard(next);
      status = next;
    });
    return () => {
      stop();
      recheck.reset();
      status = null;
    };
  });
  return {
    get status(): ProvisionalGateStatus | null {
      return status;
    },
    get view(): ProvisionalGateView | null {
      return view;
    },
    get recheck(): GateRecheckShown {
      return recheckShown;
    },
    get available(): boolean {
      return !!port();
    },
    run: () => recheck.run(),
  };
}

export type ProvisionalGateState = ReturnType<
  typeof createProvisionalGateState
>;
