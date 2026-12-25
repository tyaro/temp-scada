<script lang="ts">
  import { Modal } from "@banto/ui";
  import type { Snippet } from "svelte";
  import type { DisplayLocale } from "../localization.svelte";
  import * as m from "../paraglide/messages.js";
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
    viewer,
    user = "",
    onlogin,
    onclose,
    onerror,
    locale = "ja",
    children,
  }: {
    open: boolean;
    port: AlarmSessionPort | undefined;
    /** 小窓を開いたときの接続。null なら送らない。 */
    connectionId: string | null;
    need: AlarmLoginNeed;
    /** 見ている利用者とログインの印。替われば入れた値を捨て、送信中の応答で画面を変えない。 */
    viewer: string;
    /** 開いたときに入れておく利用者名。 */
    user?: string;
    /** ログインできた後（応答の値は使わず、今のセッションを読み直す）。 */
    onlogin: () => Promise<void>;
    onclose: () => void;
    /** 断られたとき（code）。`alarm_connection_changed` なら呼ぶ側が閉じてよい。 */
    onerror?: (code: string) => void;
    /** 小窓の言語（一覧の窓が渡す）。 */
    locale?: DisplayLocale;
    /** 小窓の説明の文。 */
    children: Snippet;
  } = $props();

  let loginUser = $state("");
  let loginPassword = $state("");
  let loginBusy = $state(false);
  /** 断られた理由の code と、そのとき要った権限。 */
  let loginIssue = $state.raw<{ code: string; need: AlarmLoginNeed } | null>(
    null,
  );
  /** 小窓を開くか、見ている利用者が替わるたびに増える番号。違えば前の人・前の回の応答。 */
  let attempt = 0;
  // svelte-ignore state_referenced_locally
  let shownViewer = viewer;
  $effect.pre(() => {
    if (viewer === shownViewer) return;
    shownViewer = viewer;
    attempt += 1;
    loginUser = "";
    loginPassword = "";
    loginIssue = null;
    loginBusy = false;
  });
  let wasOpen = false;
  $effect.pre(() => {
    if (open === wasOpen) return;
    wasOpen = open;
    // 開くたびに入れ直し、閉じたら入れたパスワードを捨てる。
    if (open) {
      attempt += 1;
      loginBusy = false;
      loginUser = user || loginUser;
    }
    loginPassword = "";
    loginIssue = null;
  });

  async function submit(event: Event) {
    event.preventDefault();
    if (!port || loginBusy) return;
    const connection = connectionId;
    if (!connection) {
      loginIssue = { code: "alarm_not_configured", need };
      return;
    }
    loginBusy = true;
    loginIssue = null;
    const mine = attempt;
    try {
      await port.login(loginUser.trim(), loginPassword, connection, need);
      // 応答の値は使わず、今のセッションを読み直す（応答を待つ間に別の窓のログアウト・
      // 別のログインが先に知らされていれば、古い応答で上書きしない。#548 オーナー）。
      await onlogin();
      if (mine === attempt) onclose();
    } catch (error) {
      if (mine !== attempt) return;
      const code = alarmErrorCode(error);
      loginIssue = { code, need };
      onerror?.(code);
    } finally {
      if (mine === attempt) {
        loginPassword = "";
        loginBusy = false;
      }
    }
  }
</script>

<div class="language" lang={locale}>
  <Modal
    {open}
    title={need === "scada"
      ? m.alarm_login_scada_title({}, { locale })
      : m.alarm_login_server_title({}, { locale })}
    messages={{ overlayClose: () => m.ui_overlay_close({}, { locale }) }}
    width="420px"
    {onclose}
  >
    <form class="alarm-login" data-alarm-login onsubmit={submit}>
      <p>{@render children()}</p>
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label"
          >{m.alarm_login_user({}, { locale })}</span
        ><input
          class="banto-field-control"
          autocomplete="username"
          bind:value={loginUser}
          disabled={loginBusy}
        /></label
      >
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label"
          >{m.alarm_login_password({}, { locale })}</span
        ><input
          class="banto-field-control"
          type="password"
          autocomplete="current-password"
          bind:value={loginPassword}
          disabled={loginBusy}
        /></label
      >
      {#if loginIssue}<p class="notice" role="alert">
          {alarmLoginErrorText(loginIssue.code, loginIssue.need, locale)}
        </p>{/if}
      <div class="toolbar">
        <button
          type="submit"
          disabled={loginBusy || !loginUser.trim() || !loginPassword}
          >{m.alarm_login_submit({}, { locale })}</button
        >

        <button type="button" disabled={loginBusy} onclick={onclose}
          >{m.alarm_login_cancel({}, { locale })}</button
        >
      </div>
    </form>
  </Modal>
</div>

<style>
  /* 枠は言語だけを付ける（小窓は画面に固定して描かれる）。 */
  .language {
    display: contents;
  }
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
