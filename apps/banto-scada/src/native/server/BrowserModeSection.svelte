<script lang="ts">
  import type { BrowserMode, ServerSettingsHost } from "./server-status";
  let {
    serviceId,
    change,
    editable,
  }: {
    serviceId: string;
    change: NonNullable<ServerSettingsHost["browserMode"]>;
    editable: boolean;
  } = $props();
  let saved = $state<BrowserMode>();
  let full = $state(false);
  let busy = $state(false);
  let error = $state(false);
  const selected = $derived<BrowserMode>(
    full ? "fullOperationWithoutLogin" : "loginRequired",
  );
  async function request(value?: BrowserMode) {
    if (busy || (value && !editable)) return;
    busy = true;
    error = false;
    try {
      const mode = await change(serviceId, value);
      if (mode !== "loginRequired" && mode !== "fullOperationWithoutLogin")
        throw new Error();
      saved = mode;
      full = mode === "fullOperationWithoutLogin";
    } catch {
      error = true;
      saved = undefined;
      full = false;
    } finally {
      busy = false;
    }
  }
</script>

<details
  ontoggle={(event) => {
    if (event.currentTarget.open) void request();
  }}
>
  <summary>ブラウザ運転のログイン設定</summary>
  <p>
    現在の版では設定の保存のみ可能です。ブラウザからの運転はまだ利用できません。
  </p>
  {#if busy}
    <p role="status">設定を確認しています…</p>
  {:else if error}
    <p role="alert">保存状態を確認できません。設定を読み直してください。</p>
    <button type="button" onclick={() => request()}>設定を読み直す</button>
  {:else if saved}
    <p role="status">
      保存済みの設定は「{saved === "loginRequired"
        ? "個人ログイン必須"
        : "ログインなしで全操作"}」です。
    </p>
    <label
      ><input
        type="checkbox"
        disabled={!editable}
        bind:checked={full}
      />ログインなしで全運転操作を許可する</label
    >
    {#if full}
      <p role="alert">
        承認済みのすべてのブラウザ端末で機器操作・設定値変更・警報 ACK
        が可能になります。ACK
        で現場のブザーが止まることがあります。履歴には端末名のみが残ります。閲覧専用の端末がある場合はオフにしてください。
      </p>
    {:else}
      <p>
        個人ログイン後に利用者の権限を適用します。閲覧専用でも Faceplate
        を開いて設定値を確認できます。
      </p>
    {/if}
    {#if editable}
      <button
        type="button"
        disabled={saved === selected}
        onclick={() => request(selected)}>ログイン設定を保存</button
      >
    {:else}
      <p>運用中は設定を変更できません。</p>
    {/if}
  {/if}
</details>

<style>
  details {
    padding-block: 0.75rem;
  }
  summary {
    cursor: pointer;
    font-weight: 600;
  }
  p {
    max-width: 48em;
    line-height: 1.6;
    margin: 0.5rem 0;
  }
  label {
    display: flex;
    gap: 0.5rem;
    align-items: center;
  }
</style>
