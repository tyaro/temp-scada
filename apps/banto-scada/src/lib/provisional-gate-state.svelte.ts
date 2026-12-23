import type { DisplayLocale } from "./localization.svelte";
import {
  createGateRecheck,
  followProvisionalGate,
  provisionalGateView,
  type GateRecheckShown,
  type ProvisionalGatePort,
  type ProvisionalGateView,
} from "./provisional-gate";
import type { ProvisionalGateStatus } from "./server-alarm-feed";

/**
 * 窓ごとの暫定 Engine の扱い（#480 P6b-5b）。gate の口を見張り、「確かめ直す」の
 * 状態を持つ。部品の初期化中（`$effect` を張れる所）で作ること。`shared` は共有の
 * 端末（届いた server の PC の扱いを出す、P6b-5c）で、案内の文が変わる。
 */
export function createProvisionalGateState(
  port: () => ProvisionalGatePort | undefined,
  options: { readonly shared?: () => boolean } = {},
) {
  let status = $state.raw<ProvisionalGateStatus | null>(null);
  let recheckShown = $state.raw<GateRecheckShown>({
    busy: false,
    answer: null,
  });
  const viewIn = (locale?: DisplayLocale) =>
    provisionalGateView(status, {
      shared: options.shared?.() ?? false,
      locale,
    });
  const view = $derived(viewIn());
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
    /** 扱いの文をその言語で。`view` は日本語。 */
    viewIn,
    get recheck(): GateRecheckShown {
      return recheckShown;
    },
    get available(): boolean {
      return !!port();
    },
    /** 「確かめ直す」を出せる（共有の端末の届いた扱いには無い）。 */
    get canRecheck(): boolean {
      return !!port()?.recheck;
    },
    run: () => recheck.run(),
  };
}

export type ProvisionalGateState = ReturnType<
  typeof createProvisionalGateState
>;
