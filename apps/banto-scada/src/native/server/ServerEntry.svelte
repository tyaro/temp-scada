<script lang="ts">
  import { onMount } from "svelte";
  import { StatusBadge } from "@banto/ui";
  import type { DisplayLocale } from "../../lib/localization.svelte";
  import * as m from "../../lib/paraglide/messages.js";
  import ServerStatusWindow from "./ServerStatusWindow.svelte";
  import { pairingsWaitingText, waitingCount } from "./pairing-approval";
  import {
    serverBadge,
    serverReasonText,
    hubLinkText,
    type ServerHost,
    type ServerSettingsHost,
    type TerminalServerStatus,
  } from "./server-status";

  /**
   * 上端の server の状態（scada-server core 設計 §3 の 12、S9b-2b）と、押すと開く
   * 状態の窓。状態は起動時・窓を開いたとき・「状態を読み直す」と、host の変化の
   * 知らせ（共有の接続・切断・失効、登録した端末の一覧、S9b-3b2）で読む。周期では
   * 読まない（窓を開かなくても上端が追う、#486 オーナー）。
   *
   * 段階 3 A3（設計 §5.4.7）: server の端末では、窓を閉じていても上端に「承認待ち
   * n 件」を出す（両方の窓。Runtime では Editor で承認するよう添える）。
   */
  let {
    host,
    settings,
    allowed = false,
    locale = "ja",
  }: {
    host: ServerHost;
    /** Editor だけが渡す（接続の設定の変更）。 */
    settings?: ServerSettingsHost;
    /** server の設定を変えてよい人か（Editor が渡す）。決めるのは host。 */
    allowed?: boolean;
    /** 上端の表示の言語（Runtime が渡す）。窓の中は日本語。 */
    locale?: DisplayLocale;
  } = $props();

  let status = $state.raw<TerminalServerStatus | null>(null);
  let statusError = $state<string | null>(null);
  let open = $state(false);
  let entry = $state<HTMLButtonElement>();
  let opener: Element | null = null;
  let generation = 0;
  /** host の変化の知らせの回数。開いている窓は端末の一覧を読み直す。 */
  let changes = $state(0);
  /** 承認待ちの件数（server の端末だけ）。 */
  let waiting = $state(0);
  let pairingGeneration = 0;
  const waitingText = $derived(
    pairingsWaitingText(waiting, settings !== undefined, locale),
  );

  const badge = $derived(serverBadge(status, statusError !== null, locale));
  /** 使えない理由（上端の title にも出す、S9b-4b2: 証明書の違いなど）。 */
  const reason = $derived(
    status
      ? (serverReasonText(status, locale) ?? hubLinkText(status, locale))
      : null,
  );

  async function refresh() {
    const mine = ++generation;
    try {
      const next = await host.status();
      if (mine !== generation) return;
      status = next;
      statusError = null;
      void countPairings(next);
    } catch (error) {
      if (mine !== generation) return;
      statusError = `server の状態を読めません（${typeof error === "string" ? error : String(error)}）。`;
    }
  }

  /** 承認待ちを数える。読めなければ出さない（窓の一覧が理由を出す）。 */
  async function countPairings(next: TerminalServerStatus) {
    const mine = ++pairingGeneration;
    if (next.state !== "embedded") {
      waiting = 0;
      return;
    }
    try {
      const list = await host.pairings();
      if (mine === pairingGeneration) waiting = waitingCount(list);
    } catch {
      if (mine === pairingGeneration) waiting = 0;
    }
  }

  onMount(() => {
    let stop: (() => void) | null = null;
    let gone = false;
    host
      .onChange(() => {
        changes += 1;
        void refresh();
      })
      .then(
        (unlisten) => {
          if (gone) unlisten();
          else stop = unlisten;
        },
        () => {},
      )
      // Read after listening, so a change between the two is not missed.
      .finally(() => {
        if (!gone) void refresh();
      });
    return () => {
      gone = true;
      stop?.();
    };
  });

  function show() {
    if (open) return;
    opener = document.activeElement;
    open = true;
  }
</script>

<button
  type="button"
  class="server-entry"
  bind:this={entry}
  onclick={show}
  title={(reason ? `${reason}\n` : "") +
    (status?.state === "embedded"
      ? m.server_open_embedded({}, { locale })
      : m.server_open({}, { locale }))}
  lang={locale}
  data-server-entry
  data-server-state={statusError ? "unknown" : (status?.state ?? "loading")}
  ><StatusBadge
    variant={badge.variant}
    label={badge.label}
  />{#if waitingText}<span class="waiting" data-server-pairings-waiting
      ><StatusBadge variant="warning" label={waitingText} /></span
    >{/if}</button
>
<!-- The window is Japanese only, whatever the bar around it says. -->
<div class="window" lang="ja">
  <ServerStatusWindow
    {open}
    {status}
    {statusError}
    {host}
    {changes}
    {settings}
    {allowed}
    onclose={() => (open = false)}
    onrefresh={() => void refresh()}
    focusFallback={() => {
      const back = opener;
      opener = null;
      if (
        back instanceof HTMLElement &&
        back.isConnected &&
        !back.closest("[inert]") &&
        back.getClientRects().length
      )
        return back;
      return entry;
    }}
  />
</div>

<style>
  .window {
    display: contents;
  }
  .server-entry {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    padding: 0;
    border: 0;
    background: none;
    cursor: pointer;
  }
  .server-entry:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
    border-radius: 4px;
  }
</style>
