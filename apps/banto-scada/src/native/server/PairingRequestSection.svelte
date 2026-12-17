<script lang="ts">
  import { onDestroy, tick, untrack } from "svelte";
  import { Button } from "@banto/ui";
  import {
    CANCELLED_TEXT,
    canCancelRequest,
    needsPolling,
    PAIRING_POLL_MS,
    PairingRequest,
    REPLACED_TEXT,
    REQUEST_QUESTION,
    requestHiccupText,
    requestLeftText,
    requestHoldsSave,
    requestNumberShown,
    requestSecondsLeft,
    requestStage,
    requestStageText,
    serverStateText,
    unfinishedText,
    type RequestState,
    requestInputIssue,
  } from "./pairing-request";
  import { MAX_TERMINAL_NAME_CHARS, type PairingHost } from "./server-status";
  import type { Recovery } from "./settings-permission";

  /**
   * 共有の端末の承認の申し込み（段階 3 A4、設計 §5.4.5・§5.4.7）。探索の候補か手入力の
   * URL の server に申し込み、server がまだ番号を出せない間は番号を出さず、両方の画面で
   * 見比べられるようになったら番号を大きく出して「一致」「中止」を問う（既定のフォーカスは
   * 中止）。窓を閉じたら読み直しを止めて申し込みを中止し、閉じる前の答えは書かない。
   */
  let {
    open,
    host,
    url,
    disabled = false,
    allowed,
    takeRecovery,
    onregistered,
    onholding,
  }: {
    open: boolean;
    host: PairingHost;
    /** 接続の設定の URL の欄（探索の候補を選ぶと入る）。 */
    url: string;
    disabled?: boolean;
    /** 申し込んでよいか（管理者か、この端末の管理者の確認を入れてある）。 */
    allowed: boolean;
    /** 入れてある確認を 1 回分だけ取り出す（欄のパスワードは消える）。 */
    takeRecovery: () => Recovery | undefined;
    /** 登録（鍵と設定の保存）が済んだ。設定を読み直す。 */
    onregistered: () => void;
    /** 手での保存を止めるか（申し込みの間。#532 Codex）が変わった。 */
    onholding: (holding: boolean) => void;
  } = $props();

  let name = $state("");
  let current = $state.raw<RequestState | null>(null);
  let now = $state(Date.now());
  let view = $state<HTMLElement>();
  /** 中止へフォーカスを移した申し込み（1 回だけ移す）。 */
  let focused = 0;

  const request = untrack(
    () =>
      new PairingRequest(
        host,
        (next) => (current = next),
        () => onregistered(),
      ),
  );
  current = request.state;

  const shown = $derived(current?.shown ?? null);
  const left = $derived(shown ? requestSecondsLeft(shown, now) : 0);
  const stage = $derived(shown ? requestStage(shown.view, left) : null);
  const number = $derived(
    shown && !current?.replaced ? requestNumberShown(shown.view, left) : null,
  );

  $effect(() => {
    if (open) untrack(() => void request.open());
    else untrack(() => request.close());
  });

  onDestroy(() => {
    request.close();
    onholding(false);
  });

  const holding = $derived(requestHoldsSave(current));
  $effect(() => {
    const held = holding;
    untrack(() => onholding(held));
  });

  $effect(() => {
    if (!open) return;
    const timer = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(timer);
  });

  const polling = $derived(open && current !== null && needsPolling(current));
  $effect(() => {
    if (!polling) return;
    const timer = setInterval(() => void request.poll(), PAIRING_POLL_MS);
    return () => clearInterval(timer);
  });

  $effect(() => {
    // 見比べられるようになったら、中止にフォーカスを置く（番号を見ずに Enter で
    // 一致させない、§5.3）。
    const attempt = number !== null ? shown?.view.attempt : undefined;
    if (attempt === undefined || attempt === focused) return;
    focused = attempt;
    void tick().then(() =>
      view
        ?.querySelector<HTMLElement>("[data-pairing-request-cancel]")
        ?.focus(),
    );
  });
</script>

<div class="request" data-pairing-request>
  <h4>承認で登録する</h4>
  <p class="detail">
    server
    の端末の運用者に、番号を見比べて承認してもらい、この端末を登録します。見つかった
    server を選ぶか、URL を入れてから申し込んでください。
  </p>
  {#if current?.unfinished}<p
      class="notice"
      role="alert"
      data-pairing-request-unfinished
    >
      {unfinishedText(current.unfinished)}
    </p>{/if}
  <label class="banto-field banto-field--stacked"
    ><span class="banto-field-label">この端末の名前</span><input
      class="banto-field-control"
      type="text"
      maxlength={MAX_TERMINAL_NAME_CHARS}
      placeholder="例: 2 号機の操作端末"
      bind:value={name}
      disabled={disabled || current?.starting}
      data-pairing-request-name
    /></label
  >
  <div class="actions">
    <Button
      variant="secondary"
      disabled={disabled || !allowed || current?.starting || current?.acting}
      onclick={() => {
        // 入力の誤りでは確認を使わない（パスワードを消さない）。
        const recovery = requestInputIssue(url, name)
          ? undefined
          : takeRecovery();
        void request.start(url, name, recovery);
      }}
      data-pairing-request-start
      >{shown || current?.cancelled || current?.replaced
        ? "申し込み直す"
        : "承認を申し込む"}</Button
    >
  </div>
  {#if current?.issue}<p class="notice" role="alert" data-pairing-request-issue>
      {current.issue}
    </p>{/if}
  {#if current?.starting}<p role="status" data-pairing-request-starting>
      server に接続して申し込んでいます…
    </p>{/if}
  {#if current?.cancelled}<p role="status" data-pairing-request-cancelled>
      {CANCELLED_TEXT}
    </p>{/if}
  {#if shown && stage}
    <div
      class="view"
      bind:this={view}
      data-pairing-request-view
      data-stage={current?.replaced ? "replaced" : stage}
      data-attempt={shown.view.attempt}
    >
      <dl>
        <dt>server の名前</dt>
        <dd data-pairing-request-server>{shown.view.serverName}</dd>
        <dt>serviceId（末尾 8 桁）</dt>
        <dd class="id" data-pairing-request-service>
          {shown.view.serviceShort}
        </dd>
      </dl>
      {#if current?.replaced}
        <p class="notice" role="alert" data-pairing-request-replaced>
          {REPLACED_TEXT}
        </p>
      {:else}
        {#if number}
          <p class="number" data-pairing-request-number>{number}</p>
          <p class="question" data-pairing-request-question>
            {REQUEST_QUESTION}
          </p>
        {/if}
        <p
          class={stage === "failed" || stage === "expired" ? "notice" : ""}
          role={stage === "failed" || stage === "expired" ? "alert" : "status"}
          data-pairing-request-state
        >
          {requestStageText(shown.view, stage)}
        </p>
        {#if canCancelRequest(shown.view) && stage !== "expired"}
          <p class="detail" data-pairing-request-left>
            {requestLeftText(left)}・<span data-pairing-request-server-state
              >{serverStateText(shown.view.serverState)}</span
            >
          </p>
          {#if shown.view.error}<p class="detail" data-pairing-request-hiccup>
              {requestHiccupText(shown.view.error)}
            </p>{/if}
          <div class="actions">
            <Button
              variant="secondary"
              disabled={current?.acting}
              onclick={() => void request.cancel()}
              data-pairing-request-cancel>中止</Button
            >
            {#if number}
              <Button
                variant="primary"
                disabled={current?.acting}
                onclick={() => void request.confirm()}
                data-pairing-request-confirm>server の画面と一致</Button
              >
            {/if}
          </div>
        {/if}
      {/if}
    </div>
  {/if}
</div>

<style>
  .request {
    display: grid;
    gap: 0.5rem;
    padding: 0.5rem 0;
    border-top: 1px solid var(--banto-border);
    border-bottom: 1px solid var(--banto-border);
  }
  h4 {
    margin: 0;
    font-size: 0.9rem;
  }
  .view {
    display: grid;
    gap: 0.5rem;
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  p {
    margin: 0;
  }
  .detail {
    color: var(--banto-text-muted);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
  }
  .id {
    font-family: var(--banto-font-mono, monospace);
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 0.3rem 0.75rem;
    margin: 0;
    font-size: 0.9rem;
  }
  dt {
    color: var(--banto-text-muted);
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .number {
    text-align: center;
    font-family: var(--banto-font-mono, monospace);
    font-size: 2.6rem;
    font-weight: 600;
    letter-spacing: 0.12em;
  }
  .question {
    text-align: center;
    font-weight: 600;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
</style>
