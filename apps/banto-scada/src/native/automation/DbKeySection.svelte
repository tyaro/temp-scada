<script lang="ts">
  import { onMount } from "svelte";
  import {
    dbKeyErrorText,
    dbKeyRegisteredText,
    dbKeyStatusText,
    type DbKeyPort,
    type DbKeyStatus,
  } from "./db-key";

  /**
   * 作業タブ「自動の処理」の「DB 操作専用キー」の節（S10b B3-2）。Project ではなく、
   * server を動かすこの PC の設定。
   */
  let { port }: { port: DbKeyPort } = $props();

  let status = $state.raw<DbKeyStatus | null>(null);
  let secret = $state("");
  let busy = $state(false);
  let removing = $state(false);
  let message = $state.raw<{ text: string; failed: boolean } | null>(null);

  async function run(action: () => Promise<string | null>, kept = "") {
    if (busy) return;
    busy = true;
    message = null;
    removing = false;
    try {
      const text = await action();
      if (text) message = { text, failed: false };
    } catch (error) {
      message = { text: dbKeyErrorText(error, kept), failed: true };
    } finally {
      busy = false;
    }
  }
  const read = () =>
    run(async () => {
      status = null;
      status = await port.read();
      return null;
    });
  onMount(read);

  function register(event: SubmitEvent) {
    event.preventDefault();
    const entered = secret.trim();
    if (!entered) return;
    // 断られても、画面に鍵を残さない。
    secret = "";
    const kept = status?.registered
      ? "前に登録した鍵は、そのまま残ります。"
      : "";
    void run(async () => {
      const answer = await port.register(entered);
      status = answer.status;
      return dbKeyRegisteredText(answer.commands);
    }, kept);
  }
  function askRemove() {
    message = null;
    removing = true;
  }
  const remove = () =>
    run(async () => {
      status = await port.remove();
      return "削除しました。";
    });
</script>

<section class="db-key" aria-label="DB 操作専用キー">
  <h3>DB 操作専用キー</h3>
  <p class="hint">
    バッチ記録を Hub の DB に保存するための鍵です。Hub
    の管理画面で発行します。Project には入らず、この PC に保存します。
  </p>
  {#if status}
    <dl class="facts">
      <dt>状態</dt>
      <dd data-db-key-status>{dbKeyStatusText(status)}</dd>
      {#if status.registered}
        <dt>登録した Hub</dt>
        <dd>{status.registered.hubId}（{status.registered.endpoint}）</dd>
      {/if}
    </dl>
  {/if}
  <form class="row" onsubmit={register}>
    <input
      type="password"
      autocomplete="off"
      aria-label="DB 操作専用キー"
      placeholder="bdb_…"
      bind:value={secret}
      disabled={busy}
    />
    <button type="submit" disabled={busy || !secret.trim()}
      >{status?.registered ? "登録し直す" : "登録"}</button
    >
    {#if status?.registered}
      <button type="button" disabled={busy} onclick={askRemove}>削除</button>
    {/if}
    <button type="button" disabled={busy} onclick={read}>読み直す</button>
  </form>
  {#if removing}
    <div class="notice" role="group" aria-label="DB 操作専用キーの削除の確認">
      <p>
        削除すると、適用中のバッチ記録は、合図のたびに記録せず「失敗」を PLC
        に返します。
      </p>
      <div class="row">
        <button type="button" onclick={remove}>削除する</button>
        <button type="button" onclick={() => (removing = false)}
          >キャンセル</button
        >
      </div>
    </div>
  {/if}
  {#if message}
    <p
      class="notice"
      class:success={!message.failed}
      role={message.failed ? "alert" : "status"}
      data-db-key-message
    >
      {message.text}
    </p>
  {/if}
</section>

<style>
  .db-key {
    display: grid;
    gap: 8px;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    padding: 8px 12px;
    margin-top: 12px;
    min-width: 0;
  }
  h3 {
    margin: 0;
    font-size: 14px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
  }
  button,
  input {
    padding: 6px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font: inherit;
    font-size: 13px;
  }
  button {
    cursor: pointer;
  }
  button:hover {
    border-color: var(--banto-primary);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  input {
    flex: 1 1 16rem;
    min-width: 0;
    max-width: 32rem;
  }
  .facts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 2px 12px;
    margin: 0;
    font-size: 12px;
  }
  .facts dd {
    margin: 0;
    word-break: break-all;
  }
  .hint {
    color: var(--banto-text-muted);
    font-size: 12px;
    margin: 0;
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .notice.success {
    border-left-color: var(--banto-success, #16a34a);
  }
  .notice p {
    margin: 0 0 6px;
  }
</style>
