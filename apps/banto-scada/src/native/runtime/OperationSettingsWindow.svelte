<script lang="ts">
  import { untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import {
    changedAtText,
    changeDoneText,
    intervalSecondsText,
    parseIntervalSeconds,
    parseRetention,
    recordSizeText,
    keyPairing,
    keyRole,
    normalizeSecret,
    OLD_KEY_CHECKS,
    OLD_KEY_REVOKE_TEXT,
    SHARED_NO_KEY_TEXT,
    operationSettingsReasonText,
    settingsErrorCode,
    writeStateText,
    type OperationKeyStatus,
    type OperationRecordSize,
    type OperationSettingsHost,
  } from "./operation-settings";
  import {
    writerText,
    type TerminalServerStatus,
  } from "../server/server-status";

  /**
   * 書込みの端末設定の窓（段階3の操作 設計 §7、O2c-4a）。書き用キーの
   * 登録・削除と「書込みを再開」。権限（運用では Admin）は host が毎回
   * 確かめ、断られたら理由を出す。秘密は入力欄から host へ送るだけで、
   * 窓を閉じたら入力を消す。host からは返らない。
   *
   * S9b-5c: 鍵は server の Hub の書き用キー。server の端末では登録の欄と旧鍵の
   * 失効の案内を出し、共有の端末では欄を出さず、鍵を持たないことと server が
   * 今書けるかを出す。
   */
  let {
    open,
    host,
    onclose,
    onchanged,
    focusFallback,
    server = null,
  }: {
    open: boolean;
    host: OperationSettingsHost;
    /** この端末の `server_status`（server の端末か共有の端末か、S9b-5c）。 */
    server?: TerminalServerStatus | null;
    onclose: () => void;
    /** 状態が変わった・読めたとき（上端の札を合わせる）。 */
    onchanged: (
      view: { status: OperationKeyStatus } | { error: string },
    ) => void;
    focusFallback?: () => HTMLElement | null | undefined;
  } = $props();

  let status = $state.raw<OperationKeyStatus | null>(null);
  /** 記録の行数（O4a）。数えるのが重いので、開いたときと保持の保存の後だけ読む。 */
  let recordSize = $state.raw<OperationRecordSize | null>(null);
  let sizeGeneration = 0;
  async function loadRecordSize() {
    const issued = ++sizeGeneration;
    try {
      const next = await host.recordSize();
      if (open && issued === sizeGeneration) recordSize = next;
    } catch {
      // 読めなければ件数を出さない（host が記録に残す）。
      if (open && issued === sizeGeneration) recordSize = null;
    }
  }
  let loadIssue = $state<string | null>(null);
  let secret = $state("");
  let busy = $state(false);
  let issue = $state<string | null>(null);
  let done = $state<string | null>(null);
  let confirmingDelete = $state(false);
  /** 最小間隔の入力（秒）。読めた・変えた状態で書き直す。 */
  let intervalInput = $state("");
  /** 記録の保持の入力（日数・件数）。読めた・変えた状態で書き直す。 */
  let retentionDaysInput = $state("");
  let retentionCountInput = $state("");
  function show(next: OperationKeyStatus) {
    status = next;
    intervalInput = intervalSecondsText(next.minIntervalMs);
    retentionDaysInput = String(next.retention.days);
    retentionCountInput = String(next.retention.count);
  }

  const pairing = $derived(status ? keyPairing(status) : "none");
  const role = $derived(keyRole(server));

  /**
   * 読込みと変更の世代。変更を始めるたび・読むたびに進め、古い読込みの答え
   * では窓と上端の札を上書きしない。
   */
  let generation = 0;
  async function load() {
    const issued = ++generation;
    try {
      const next = await host.status();
      if (!open || issued !== generation) return;
      show(next);
      loadIssue = null;
      onchanged({ status: next });
    } catch (error) {
      if (!open || issued !== generation) return;
      const code = settingsErrorCode(error);
      loadIssue = operationSettingsReasonText(code);
      onchanged({ error: code });
    }
  }

  $effect(() => {
    if (!open) return;
    untrack(() => {
      status = null;
      recordSize = null;
      loadIssue = issue = done = null;
      confirmingDelete = false;
      void load();
      void loadRecordSize();
    });
    return () => {
      // 窓を閉じたら入力した秘密を残さない。
      secret = "";
    };
  });

  async function change(
    kind: "register" | "remove" | "resume" | "interval" | "retention",
    run: () => Promise<OperationKeyStatus>,
  ) {
    if (busy) return;
    busy = true;
    issue = done = null;
    generation++;
    try {
      const next = await run();
      show(next);
      done = changeDoneText(kind, next);
      if (kind === "register") secret = "";
      if (kind === "retention") void loadRecordSize();
      onchanged({ status: next });
    } catch (error) {
      const code = settingsErrorCode(error);
      issue = operationSettingsReasonText(code);
      // 拒否の後も今の状態を読み直す（ほかの窓・書込みで変わっていることがある）。
      // 読み終わるまで次の変更を受けない。
      await load();
    } finally {
      busy = false;
      confirmingDelete = false;
    }
  }

  function register(event: SubmitEvent) {
    event.preventDefault();
    const value = normalizeSecret(secret);
    if (!value) {
      issue = "書き用キーを入れてください。";
      done = null;
      return;
    }
    void change("register", () => host.register(value));
  }

  function saveInterval(event: SubmitEvent) {
    event.preventDefault();
    const ms = parseIntervalSeconds(intervalInput);
    if (ms === null) {
      issue = operationSettingsReasonText("invalid_interval");
      done = null;
      return;
    }
    void change("interval", () => host.setMinInterval(ms));
  }

  function saveRetention(event: SubmitEvent) {
    event.preventDefault();
    const retention = parseRetention(retentionDaysInput, retentionCountInput);
    if (retention === null) {
      issue = operationSettingsReasonText("invalid_retention");
      done = null;
      return;
    }
    void change("retention", () =>
      host.setRetention(retention.days, retention.count),
    );
  }
</script>

<Modal {open} title="書込みの端末設定" width="600px" {onclose} {focusFallback}>
  <div class="operation-settings" data-operation-settings>
    <p class="lead">
      この端末だけの設定です（Project には保存しません）。書き用キーは Hub
      の管理者が発行します。
    </p>
    {#if loadIssue}<p class="notice" role="alert">{loadIssue}</p>{/if}

    {#if role === "shared"}
      <section aria-label="書き用キー" data-operation-key-shared>
        <h3>書き用キー</h3>
        <p>{SHARED_NO_KEY_TEXT}</p>
        <p data-operation-server-writer={server?.server?.writer ?? "unknown"}>
          server の書込み: {server?.state === "connected" && server.server
            ? writerText(server.server.writer).text
            : "server に接続できないため、今は書けません"}
        </p>
        <p class="hint" data-operation-old-key-revoke>
          この端末に前の版で登録した書き用キーは消しました。Hub
          の側では有効なまま残るので、Hub
          の管理画面で失効させてください（読取りのキーは失効させません）。
        </p>
      </section>
    {:else}
      <section
        aria-label="server の Hub の書き用キー"
        data-operation-key-server
      >
        <h3>server の Hub の書き用キー</h3>
        <p class="hint">
          この端末は scada-server を動かしています。ここで登録するキーは server
          の書き用キーで、この端末と共有の端末のすべての書込みを、server
          がこのキーで Hub へ送ります。
        </p>
        {#if !status}
          <p role="status">{loadIssue ? "" : "読込み中…"}</p>
        {:else}
          <dl>
            <dt>Hub の接続先</dt>
            <dd data-operation-hub-endpoint>
              {status.hubEndpoint ??
                "（保存されていません。Editor で Hub に接続してください）"}
            </dd>
            <dt>キー</dt>
            <dd data-operation-key>
              {#if pairing === "none"}
                登録されていません
              {:else}
                登録済み（{status.keyEndpoint}）
              {/if}
            </dd>
          </dl>
          {#if pairing === "mismatch"}
            <p class="notice" role="status" data-operation-key-mismatch>
              登録したときの接続先と今の Hub
              の接続先が違うため、書込みしません。登録し直してください。
            </p>
          {/if}
        {/if}

        {#if server?.server}
          <p data-operation-server-writer={server.server.writer ?? "unknown"}>
            server の書込み: {writerText(server.server.writer).text}
          </p>
        {/if}

        <form class="register" onsubmit={register} data-operation-key-form>
          <label for="operation-write-key"
            >{pairing === "none"
              ? "書き用キーを登録する"
              : "書き用キーを登録し直す"}</label
          >
          <div class="row">
            <input
              id="operation-write-key"
              type="password"
              autocomplete="off"
              spellcheck="false"
              bind:value={secret}
              oninput={() => (issue = done = null)}
              disabled={busy || !status}
            />
            <button type="submit" disabled={busy || !status}>登録</button>
          </div>
          <small
            >キーの値は画面に戻りません。登録し直すと、前のキーはこの端末から消えます（Hub
            の側では失効させるまで有効です）。</small
          >
        </form>

        {#if status && pairing !== "none"}
          <div class="delete">
            {#if confirmingDelete}
              <span role="status"
                >削除すると、この端末からは書込みしません。削除しますか？</span
              >
              <button
                type="button"
                class="danger"
                disabled={busy}
                onclick={() => void change("remove", host.remove)}
                >削除する</button
              >
              <button
                type="button"
                disabled={busy}
                onclick={() => (confirmingDelete = false)}>取消</button
              >
            {:else}
              <button
                type="button"
                disabled={busy}
                onclick={() => {
                  issue = done = null;
                  confirmingDelete = true;
                }}>キーを削除</button
              >
            {/if}
          </div>
        {/if}

        <details class="revoke" data-operation-old-key-revoke>
          <summary>前の版の端末の書き用キー（Hub の側での失効）</summary>
          <p>{OLD_KEY_REVOKE_TEXT}</p>
          <p>札掛けを供用する前に、次を分けて確かめ、記録してください。</p>
          <ol>
            {#each OLD_KEY_CHECKS as check (check)}<li>{check}</li>{/each}
          </ol>
        </details>
      </section>
    {/if}

    {#if status}
      {#if role !== "shared"}
        <section aria-label="書込みの状態">
          <h3>書込みの状態</h3>
          <p data-operation-write-state={status.write.state}>
            {writeStateText(status.write.state)}
          </p>
          {#if status.write.changedAtMs !== null}
            <p class="hint">
              変わった時刻: {changedAtText(status.write.changedAtMs)}
            </p>
          {/if}
          {#if status.write.state === "stopped"}
            <button
              type="button"
              disabled={busy}
              onclick={() => void change("resume", host.resume)}
              >書込みを再開</button
            >
          {/if}
        </section>
      {/if}

      <section aria-label="書込みの最小間隔">
        <h3>書込みの最小間隔</h3>
        <form class="register" onsubmit={saveInterval} data-operation-interval>
          <label for="operation-min-interval"
            >前の書込みからの最小の間隔（秒）</label
          >
          <div class="row">
            <input
              id="operation-min-interval"
              class="interval"
              type="text"
              inputmode="decimal"
              autocomplete="off"
              bind:value={intervalInput}
              oninput={() => (issue = done = null)}
              disabled={busy}
            />
            <button type="submit" disabled={busy}>保存</button>
          </div>
          <small
            >0（なし）か 0.1〜60 秒。普段は 0 にします。回数制限のある旧版の
            Hub（v0.3.0-alpha.7
            以前）につなぐときだけ、書き用キーが止められないよう Hub
            の制限に合わせてください。旧版の Hub
            は、ほかの端末や管理画面からの書込みも合わせて数えるので、間隔だけでは防ぎ切れません。入れると、間隔の内の操作は、停止やほかの端末の操作も「前の書込みから間がありません」で断ります。</small
          >
        </form>
      </section>

      <section aria-label="記録の保持">
        <h3>記録の保持</h3>
        <form
          class="register"
          onsubmit={saveRetention}
          data-operation-retention
        >
          <div class="row">
            <label for="operation-retention-days">日数</label>
            <input
              id="operation-retention-days"
              class="interval"
              type="text"
              inputmode="numeric"
              autocomplete="off"
              bind:value={retentionDaysInput}
              oninput={() => (issue = done = null)}
              disabled={busy}
            />
            <label for="operation-retention-count">件数</label>
            <input
              id="operation-retention-count"
              class="interval"
              type="text"
              inputmode="numeric"
              autocomplete="off"
              bind:value={retentionCountInput}
              oninput={() => (issue = done = null)}
              disabled={busy}
            />
            <button type="submit" disabled={busy}>保存</button>
          </div>
          <small
            >1〜3650 日、10000〜10000000
            件。どちらかを超えた古い記録から消します（結果を待つ記録は消しません）。</small
          >
          {#if recordSize}<p class="hint" data-operation-record-size>
              {recordSizeText(recordSize)}
            </p>{/if}
        </form>
      </section>
    {/if}

    {#if issue}<p class="notice" role="alert" data-operation-settings-issue>
        {issue}
      </p>{/if}
    {#if done}<p role="status" data-operation-settings-done>{done}</p>{/if}
  </div>
</Modal>

<style>
  .operation-settings {
    display: flex;
    flex-direction: column;
    gap: 12px;
    font-size: 13px;
  }
  .lead,
  .hint,
  small {
    color: var(--banto-text-muted);
  }
  .lead,
  p {
    margin: 0;
  }
  h3 {
    margin: 0 0 6px;
    font-size: 13px;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  section > button {
    align-self: flex-start;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 12px;
    margin: 0;
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .register {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .row {
    display: flex;
    gap: 8px;
  }
  .row input {
    flex: 1;
    min-width: 0;
  }
  .row input.interval {
    flex: 0 0 8em;
  }
  .delete {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .notice {
    color: var(--banto-danger, #b42318);
  }
  .revoke ol {
    margin: 4px 0 0;
    padding-left: 1.5em;
  }
  .revoke p {
    margin-top: 4px;
  }
  input,
  button {
    padding: 4px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
  }
  button.danger {
    border-color: var(--banto-danger, #b42318);
    color: var(--banto-danger, #b42318);
  }
  button:disabled,
  input:disabled {
    opacity: 0.6;
  }
</style>
