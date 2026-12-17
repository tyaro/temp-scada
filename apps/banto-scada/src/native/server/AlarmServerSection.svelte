<script lang="ts">
  import { untrack } from "svelte";
  import {
    ALARM_KEY_REAPPLY_TEXT,
    ALARM_SOURCE_TEXT,
    alarmKeyReapplyErrorText,
    alarmMirrorStateText,
    alarmMirrorTone,
    alarmServerDraftOf,
    alarmServerFromDraft,
    alarmSettingErrorText,
    alarmTlsText,
    createAlarmStatusReader,
    needsFingerprint,
    offersAlarmKeyReapply,
    type AlarmServerDraft,
    type AlarmServerSettingHost,
    type AlarmServerStatusView,
    type AlarmSettingView,
    type AlarmSource,
  } from "./alarm-server-setting";
  import { SERVER_SETTINGS_ADMIN_TEXT } from "./settings-permission";
  import ProvisionalGateNotice from "../../lib/ProvisionalGateNotice.svelte";
  import { createProvisionalGateState } from "../../lib/provisional-gate-state.svelte";
  import {
    alarmSourceRevertRefusalText,
    alarmSourceSwitchRefusalText,
  } from "../../lib/provisional-gate";

  /**
   * server の設定の「警報サーバー」の節（#480 P6b-2a、警報サーバーの接続の設計
   * §3.4・§7）。server の端末の Editor だけに出す。URL・指紋・読む鍵を保存すると、
   * 新しい接続の id で server の写しがすぐ切り替わる。鍵は保存の時に一度だけ host へ
   * 渡し、画面には「保存済み」だけを出す。「警報の元」の切替の確かめは host
   * （P6b-5a）で、ここは断られた理由・切替の保留・「確かめ直す」・「暫定に戻す」を出す
   * （P6b-5b、§7）。
   */
  let {
    open,
    host,
    allowed,
  }: {
    open: boolean;
    host: AlarmServerSettingHost;
    /** 設定を変えてよい人か（初期設定ではログイン不要、運用では管理者）。 */
    allowed: boolean;
  } = $props();

  let view = $state.raw<AlarmSettingView | null>(null);
  let draft = $state<AlarmServerDraft | null>(null);
  let source = $state<AlarmSource>("provisional");
  let status = $state.raw<AlarmServerStatusView | null>(null);
  let loadIssue = $state<string | null>(null);
  let statusIssue = $state<string | null>(null);
  let saveIssue = $state<string | null>(null);
  let savedText = $state<string | null>(null);
  let reapplyIssue = $state<string | null>(null);
  let busy = $state(false);
  let confirmingRemove = $state(false);
  let generation = 0;

  // 開いている間だけ gate を見張る（閉じたら答えも捨てる）。
  const gate = createProvisionalGateState(() => (open ? host.gate : undefined));
  /**
   * 切替の保留の間は「暫定に戻す」を出す。適用の失敗はこの窓では分からないが、host は
   * 警報サーバーに未適用と確かめられたときだけ戻すので、保留の間はいつ押しても安全。
   */
  const offersRevert = $derived(gate.status?.switchPending === true);

  const https = $derived(draft ? needsFingerprint(draft.url) : false);
  const tlsText = $derived(status ? alarmTlsText(status) : null);

  // 出している接続の id と違う接続の状態は出さない（alarm-server-setting.ts）。
  const statusReader = createAlarmStatusReader(
    () => host.status(),
    (shown) => {
      status = shown.status;
      statusIssue = shown.issue;
    },
  );
  const loadStatus = () => statusReader.read();

  function take(next: AlarmSettingView) {
    view = next;
    statusReader.setConnection(next.server?.connectionId ?? null);
    draft = alarmServerDraftOf(next);
    source = next.alarmSource;
  }

  async function load() {
    const mine = ++generation;
    try {
      const next = await host.get();
      if (mine !== generation) return;
      take(next);
      loadIssue = null;
    } catch (error) {
      if (mine !== generation) return;
      loadIssue = alarmSettingErrorText(error);
    }
    await loadStatus();
  }

  $effect(() => {
    if (open) {
      untrack(() => void load());
      return;
    }
    untrack(() => {
      generation += 1;
      statusReader.reset();
      view = null;
      draft = null;
      loadIssue = null;
      saveIssue = null;
      savedText = null;
      reapplyIssue = null;
      confirmingRemove = false;
    });
  });

  async function run(
    action: () => Promise<AlarmSettingView>,
    done: string,
    refusal: (error: unknown) => string | null = () => null,
  ): Promise<void> {
    if (busy) return;
    busy = true;
    saveIssue = null;
    savedText = null;
    try {
      take(await action());
      savedText = done;
      confirmingRemove = false;
    } catch (error) {
      const refused = refusal(error);
      saveIssue = refused ?? alarmSettingErrorText(error);
      // 断った host は警報の元を戻している: 画面の選択も今の設定に合わせる。
      if (refused) void reloadSetting();
    } finally {
      busy = false;
      void loadStatus();
    }
  }

  async function reloadSetting() {
    const mine = generation;
    try {
      const next = await host.get();
      if (mine === generation) take(next);
    } catch {
      // 読めなければ前の表示のまま（誤りの文は出している）。
    }
  }

  function save(event: SubmitEvent) {
    event.preventDefault();
    if (!draft) return;
    const built = alarmServerFromDraft(draft);
    if ("issue" in built) {
      saveIssue = built.issue;
      savedText = null;
      return;
    }
    void run(
      () => host.save(built.url, built.certificateFingerprint, built.readKey),
      "保存しました。新しい接続で警報サーバーを読み始めます。",
    );
  }

  // 起動のときに読めなかった鍵を読み直し、同じ接続の id で当て直す（新しい id は
  // 取らず、設定も書かない）。結果は状態を読み直して出す。
  async function reapply() {
    if (busy) return;
    busy = true;
    reapplyIssue = null;
    try {
      await host.reapply();
    } catch (error) {
      reapplyIssue = alarmKeyReapplyErrorText(error);
    } finally {
      busy = false;
      await loadStatus();
    }
  }

  function saveSource(event: SubmitEvent) {
    event.preventDefault();
    void run(
      () => host.setSource(source),
      "警報の元を保存しました。",
      alarmSourceSwitchRefusalText,
    );
  }

  function revert() {
    void run(
      () => host.revert(),
      "警報の元を暫定の警報 Engine に戻しました。",
      alarmSourceRevertRefusalText,
    );
  }
</script>

<section class="part" data-alarm-server>
  <h3>警報サーバー</h3>
  {#if loadIssue}<p class="notice" role="alert" data-alarm-server-load-issue>
      {loadIssue}
    </p>{/if}

  <dl>
    <dt>状態</dt>
    <dd>
      {#if status}
        <span
          class="state"
          data-tone={alarmMirrorTone(status.mirror.state)}
          data-alarm-server-state={status.mirror.state}
          >{alarmMirrorStateText(status.mirror.state)}</span
        >
      {:else if statusIssue}
        <span data-alarm-server-state-issue>{statusIssue}</span>
      {:else}
        <span role="status">読んでいます…</span>
      {/if}
    </dd>
    {#if view?.server}
      <dt>接続の id</dt>
      <dd class="id" data-alarm-server-connection-id>
        {view.server.connectionId}
      </dd>
    {/if}
  </dl>
  {#if status?.mirror.reason && status.mirror.state !== "live"}
    <p class="detail" data-alarm-server-reason>{status.mirror.reason}</p>
  {/if}
  {#if tlsText}<p class="notice" role="status" data-alarm-server-tls>
      {tlsText}
    </p>{/if}
  {#if status?.mirror.state === "alarm_key_unreadable"}<p
      class="notice"
      role="status"
      data-alarm-server-key-unreadable
    >
      {ALARM_KEY_REAPPLY_TEXT}
    </p>{/if}
  {#if reapplyIssue}<p
      class="notice"
      role="alert"
      data-alarm-server-reapply-issue
    >
      {reapplyIssue}
    </p>{/if}
  <div class="actions">
    <button
      type="button"
      disabled={busy}
      onclick={() => void loadStatus()}
      data-alarm-server-refresh>状態を読み直す</button
    >
    {#if status && offersAlarmKeyReapply(status.mirror.state)}
      <button
        type="button"
        disabled={busy || !allowed}
        onclick={() => void reapply()}
        data-alarm-server-reapply>鍵を読み直して当て直す</button
      >
    {/if}
  </div>

  {#if draft && view}
    {#if !allowed}
      <p class="notice" role="status" data-server-settings-admin>
        {SERVER_SETTINGS_ADMIN_TEXT}
      </p>
    {/if}
    <form class="form" onsubmit={save} data-alarm-server-form>
      <fieldset disabled={busy || !allowed}>
        <legend>接続（保存するとすぐ切り替わります）</legend>
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">URL</span><input
            class="banto-field-control id"
            type="text"
            spellcheck="false"
            autocomplete="off"
            placeholder="http://127.0.0.1:8725"
            bind:value={draft.url}
            data-alarm-server-url
          /></label
        >
        <p class="detail">
          同じ PC なら http://127.0.0.1:8725、別の PC なら https://&lt;IP
          アドレス&gt;:&lt;ポート&gt; と証明書の指紋を入れます。
        </p>
        {#if https}
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">証明書の指紋（SHA-256）</span
            ><input
              class="banto-field-control id"
              type="text"
              spellcheck="false"
              autocomplete="off"
              placeholder="AB:CD:…"
              bind:value={draft.fingerprint}
              data-alarm-server-fingerprint
            /></label
          >
          <p class="detail" data-alarm-server-fingerprint-hint>
            警報サーバーの管理者が、サービスを起動した後に
            <code>banto-alarm-server tls-fingerprint</code>
            を実行して出した値を入れます（<code>prepare-tls</code> の値は使いません）。
          </p>
        {/if}
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label"
            >読む鍵{#if view.keyStored}<span
                class="stored"
                data-alarm-server-key-stored>（保存済み）</span
              >{:else if view.keyStored === null && view.server}<span
                class="stored"
                data-alarm-server-key-unknown
                >（資格情報ストアを読めず、保存済みか分かりません）</span
              >{/if}</span
          ><input
            class="banto-field-control id"
            type="password"
            autocomplete="off"
            placeholder={view.keyStored
              ? "保存済み（保存し直すときは入れ直す）"
              : ""}
            bind:value={draft.readKey}
            data-alarm-server-key
          /></label
        >
        <p class="detail">
          保存のたびに接続の id
          が新しくなるため、URL・指紋を保存するときは鍵も毎回入れます。鍵は
          Windows の資格情報ストアに置き、画面には戻りません。
        </p>
      </fieldset>
      <div class="actions">
        <button type="submit" disabled={busy || !allowed} data-alarm-server-save
          >{busy ? "保存しています…" : "保存"}</button
        >
        {#if view.server && !confirmingRemove}
          <button
            type="button"
            disabled={busy || !allowed}
            onclick={() => {
              confirmingRemove = true;
              saveIssue = null;
              savedText = null;
            }}
            data-alarm-server-remove>消す</button
          >
        {/if}
      </div>
    </form>
    {#if confirmingRemove}
      <div class="confirm" data-alarm-server-remove-confirm>
        <p>
          警報サーバーの接続の設定と読む鍵を消します。server
          は警報サーバーを読まなくなります。
        </p>
        <div class="actions">
          <button
            type="button"
            class="danger"
            disabled={busy || !allowed}
            onclick={() =>
              void run(() => host.remove(), "警報サーバーの設定を消しました。")}
            data-alarm-server-remove-yes>消す</button
          >
          <button
            type="button"
            disabled={busy}
            onclick={() => (confirmingRemove = false)}>やめる</button
          >
        </div>
      </div>
    {/if}

    <form class="form" onsubmit={saveSource} data-alarm-source-form>
      <fieldset disabled={busy || !allowed}>
        <legend>警報の元</legend>
        {#each ["provisional", "alarmServer"] as const as option (option)}
          <label class="check"
            ><input
              type="radio"
              name="alarm-source"
              value={option}
              bind:group={source}
              data-alarm-source={option}
            />{ALARM_SOURCE_TEXT[option]}</label
          >
        {/each}
        <p class="detail">
          警報サーバーへ切り替えると、この PC の暫定の警報 Engine
          を止め、未確認の警報が残っていないか確かめます。その後、Editor
          から警報サーバーへ定義を適用するまでは「切替保留・判定状態未確認」と出ます。
        </p>
      </fieldset>
      {#if host.gate}<ProvisionalGateNotice {gate} />{/if}
      <div class="actions">
        <button
          type="submit"
          disabled={busy || !allowed || source === view.alarmSource}
          data-alarm-source-save>警報の元を保存</button
        >
        {#if offersRevert}
          <button
            type="button"
            disabled={busy || !allowed}
            onclick={revert}
            data-alarm-source-revert>暫定に戻す</button
          >
        {/if}
      </div>
    </form>
  {/if}
  {#if saveIssue}<p class="notice" role="alert" data-alarm-server-save-issue>
      {saveIssue}
    </p>{/if}
  {#if savedText}<p role="status" data-alarm-server-saved>
      {savedText}
    </p>{/if}
</section>

<style>
  .part {
    display: grid;
    gap: 0.5rem;
    padding-top: 0.75rem;
    border-top: 1px solid var(--banto-border);
  }
  .part h3 {
    margin: 0;
    font-size: 0.95rem;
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
  .id {
    font-family: var(--banto-font-mono, monospace);
  }
  .state[data-tone="success"] {
    color: var(--banto-success, #15803d);
  }
  .state[data-tone="warning"] {
    color: var(--banto-warning, #d97706);
  }
  .state[data-tone="danger"] {
    color: var(--banto-danger, #b91c1c);
  }
  .stored {
    margin-left: 0.35rem;
    color: var(--banto-text-muted);
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .detail {
    margin: 0;
    color: var(--banto-text-muted);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
  }
  .actions {
    display: flex;
    gap: 0.5rem;
  }
  .form {
    display: grid;
    gap: 0.5rem;
  }
  fieldset {
    display: grid;
    gap: 0.4rem;
    margin: 0;
    padding: 0.4rem 0.6rem;
    border: 1px solid var(--banto-border);
  }
  .check {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
  }
  .confirm {
    display: grid;
    gap: 0.4rem;
    padding: 0.4rem 0.6rem;
    border: 1px solid var(--banto-border);
  }
  .confirm p {
    margin: 0;
  }
  .danger {
    color: var(--banto-danger, #b91c1c);
  }
</style>
