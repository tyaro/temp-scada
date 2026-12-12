<script lang="ts">
  import { Modal } from "@banto/ui";
  import type { Snippet } from "svelte";
  import {
    alarmErrorCode,
    alarmLoginErrorText,
    type AlarmLoginNeed,
    type AlarmSessionPort,
  } from "../alarm-server-session";

  /**
   * 警報サーバーへのログインの小窓（§6.1。一覧の窓と定義の作業タブが使う）。
   * I8 の ACK は SCADA の共通認証、定義の適用と P6b は警報サーバーで照合する。接続が
   * 変われば呼ぶ側が閉じる。ログインの後に ACK・適用を自動で送らない。
   */
  let {
    open,
    port,
    connectionId,
    need,
    user = "",
    onlogin,
    onclose,
    onerror,
    children,
  }: {
    open: boolean;
    port: AlarmSessionPort | undefined;
    /** 小窓を開いたときの接続。null なら送らない。 */
    connectionId: string | null;
    need: AlarmLoginNeed;
    /** 開いたときに入れておく利用者名。 */
    user?: string;
    /** ログインできた後（応答の値は使わず、今のセッションを読み直す）。 */
    onlogin: () => Promise<void>;
    onclose: () => void;
    /** 断られたとき（code）。`alarm_connection_changed` なら呼ぶ側が閉じてよい。 */
    onerror?: (code: string) => void;
    /** 小窓の説明の文。 */
    children: Snippet;
  } = $props();

  let loginUser = $state("");
  let loginPassword = $state("");
  let loginBusy = $state(false);
  let loginIssue = $state<string | null>(null);
  let wasOpen = false;
  $effect.pre(() => {
    if (open === wasOpen) return;
    wasOpen = open;
    // 開くたびに入れ直し、閉じたら入れたパスワードを捨てる。
    if (open) loginUser = user || loginUser;
    loginPassword = "";
    loginIssue = null;
  });

  async function submit(event: Event, viewer = false) {
    event.preventDefault();
    if (!port || loginBusy) return;
    const connection = connectionId;
    if (!connection) {
      loginIssue = alarmLoginErrorText("alarm_not_configured", need);
      return;
    }
    loginBusy = true;
    loginIssue = null;
    try {
      if (viewer) await port.login("", "", connection, "viewer");
      else await port.login(loginUser.trim(), loginPassword, connection, need);
      // 応答の値は使わず、今のセッションを読み直す（応答を待つ間に別の窓のログアウト・
      // 別のログインが先に知らされていれば、古い応答で上書きしない。#548 オーナー）。
      await onlogin();
      onclose();
    } catch (error) {
      const code = alarmErrorCode(error);
      loginIssue = alarmLoginErrorText(code, need);
      onerror?.(code);
    } finally {
      loginPassword = "";
      loginBusy = false;
    }
  }
</script>

<Modal
  {open}
  title={need === "scada" ? "SCADA の確認者" : "警報サーバーへのログイン"}
  width="420px"
  {onclose}
>
  <form class="alarm-login" data-alarm-login onsubmit={submit}>
    <p>{@render children()}</p>
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label">利用者名</span><input
        class="banto-field-control"
        autocomplete="username"
        bind:value={loginUser}
        disabled={loginBusy}
      /></label
    >
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label">パスワード</span><input
        class="banto-field-control"
        type="password"
        autocomplete="current-password"
        bind:value={loginPassword}
        disabled={loginBusy}
      /></label
    >
    {#if loginIssue}<p class="notice" role="alert">{loginIssue}</p>{/if}
    <div class="toolbar">
      <button
        type="submit"
        disabled={loginBusy || !loginUser.trim() || !loginPassword}
        >ログイン</button
      >
      {#if need === "scada"}
        <button
          type="button"
          disabled={loginBusy || !!loginUser || !!loginPassword}
          onclick={(event) => submit(event, true)}
          >登録端末の閲覧者として続ける</button
        >
      {/if}
      <button type="button" disabled={loginBusy} onclick={onclose}
        >キャンセル</button
      >
    </div>
  </form>
</Modal>

<style>
  .alarm-login {
    display: grid;
    gap: 0.75rem;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 0.5rem;
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
</style>
