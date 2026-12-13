<script lang="ts">
  import { Modal } from "@banto/ui";
  import { untrack } from "svelte";
  import type {
    AlarmApplyOutcome,
    AlarmApplyStatus,
    AlarmDefinitionsApplyPort,
  } from "../alarm-definitions-apply";
  import {
    alarmApplyDiffOf,
    alarmApplyErrorCodeText,
    alarmApplyErrorMessage,
    alarmApplyOutcomeMessage,
    alarmApplyRefusalText,
    alarmComparisonText,
    alarmExcludedText,
    type AlarmApplyDiff,
    type AlarmApplyMessage,
  } from "../alarm-definitions-apply-view";
  import {
    alarmErrorCode,
    alarmSessionText,
    type AlarmSessionPort,
  } from "../alarm-server-session";
  import type { AlarmSourceName } from "../server-alarm-feed";
  import AlarmServerLogin from "../alarm-list/AlarmServerLogin.svelte";
  import { trackAlarmSession } from "../alarm-list/alarm-session-view.svelte";

  /**
   * 定義の作業タブの「警報サーバー」の節（#480 P6b-4b、警報サーバー接続の設計 §4）。
   * 保存済みの Project（`fileId`）の送る列と、server 経由の適用済みの版を比べて出し、
   * ログイン・差分の確認の後に、画面が見た `GET` で 1 回だけ適用する。送り直さない。
   */
  let {
    port,
    sessionPort,
    fileId,
    saves,
    unsaved,
    alarmSource,
    onproblems,
  }: {
    port: AlarmDefinitionsApplyPort;
    sessionPort: AlarmSessionPort | undefined;
    /** 保存済みの Project のファイル（未保存なら null）。 */
    fileId: number | null;
    /** 保存・読込のたびに進む（同じファイルに保存し直したときも読み直す）。 */
    saves: number;
    /** 保存していない変更がある。 */
    unsaved: boolean;
    alarmSource: AlarmSourceName | null;
    /** `invalid_definitions` の保存済みの Project の行（0 始まり）。 */
    onproblems: (rows: ReadonlyMap<string, readonly string[]>) => void;
  } = $props();

  // この節を見せている間は、ログインを見せる窓として数えてもらう（§9 の Q3）。
  const sessionView = trackAlarmSession(
    () => sessionPort,
    () => true,
  );
  const session = $derived(sessionView.session);

  let status = $state.raw<AlarmApplyStatus | null>(null);
  /** 表示中の状態の読み先（ファイル）。 */
  let statusFile = $state<number | null>(null);
  let statusIssue = $state<string | null>(null);
  let reading = $state(false);
  let readSeq = 0;
  let message = $state.raw<AlarmApplyMessage | null>(null);
  let applying = $state(false);

  /** 状態を読み直す。待つ間に読み先が変わるか、後の読み直しが始まったら捨てる。 */
  async function read() {
    const file = fileId;
    const seq = ++readSeq;
    if (file === null) {
      status = null;
      statusFile = null;
      statusIssue = null;
      reading = false;
      return;
    }
    reading = true;
    try {
      const next = await port.status(file);
      if (seq !== readSeq || file !== fileId) return;
      if (
        confirm &&
        (confirm.status.definitions.connectionId !==
          next.definitions.connectionId ||
          confirm.status.definitions.hubId !== next.definitions.hubId)
      ) {
        confirm = null;
        message = {
          tone: "error",
          text: alarmApplyErrorCodeText("alarm_connection_changed"),
          problems: new Map(),
        };
        onproblems(new Map());
      }
      status = next;
      statusFile = file;
      statusIssue = null;
    } catch (error) {
      if (seq !== readSeq || file !== fileId) return;
      status = null;
      statusFile = file;
      statusIssue = alarmApplyErrorCodeText(alarmErrorCode(error));
    } finally {
      if (seq === readSeq) reading = false;
    }
  }
  // 読み先・保存・警報の元が変われば読み直す。
  $effect(() => {
    void fileId;
    void saves;
    void alarmSource;
    untrack(() => {
      if (statusFile !== fileId) {
        // 別のファイルの表示・結果・行の印・開いている確認を残さない。
        confirm = null;
        status = null;
        message = null;
        onproblems(new Map());
      }
      void read();
    });
  });

  const shownConnection = $derived(
    status && statusFile === fileId ? status.definitions.connectionId : null,
  );
  const shownHub = $derived(
    status && statusFile === fileId ? status.definitions.hubId : null,
  );
  const applied = $derived(
    status?.definitions.state.kind === "applied"
      ? status.definitions.state
      : null,
  );
  const provisional = $derived(alarmSource === "provisional");
  const takeover = $derived(status?.comparison === "otherProject");
  /** 押せない理由（押せるなら null）。 */
  const blocked = $derived.by(() => {
    if (!status || statusFile !== fileId) return "読み込み中";
    if (provisional) return "警報の元が暫定 Engine";
    if (status.refusal) return alarmApplyRefusalText(status.refusal);
    if (!status.sending) return "送る定義がありません";
    if (status.comparison === "unknownHub") return "別の Hub";
    if (status.comparison === "same") return "適用済みと同じ";
    return null;
  });

  // ログインの小窓（§6.1）。開いたときの接続にだけ送り、接続が変われば閉じる。
  let loginOpen = $state(false);
  let loginConnection = $state<string | null>(null);
  $effect(() => {
    const id = shownConnection;
    untrack(() => {
      if (!loginOpen || loginConnection === id) return;
      loginOpen = false;
      loginConnection = null;
    });
  });
  function closeLogin() {
    loginOpen = false;
    loginConnection = null;
    // ログインの後も適用は送らない。読み直して、もう一度押してもらう。
    void read();
  }

  /** 差分の確認（§4）。押したときの状態・ログインを持つ。 */
  let confirm = $state.raw<{
    status: AlarmApplyStatus;
    file: number;
    generation: number;
    takeover: boolean;
    diff: AlarmApplyDiff;
  } | null>(null);

  function press() {
    if (blocked || applying || !status || fileId === null) return;
    message = null;
    const connection = status.definitions.connectionId;
    if (!session || session.connectionId !== connection) {
      loginConnection = connection;
      loginOpen = true;
      return;
    }
    if (!session.canDefine) {
      message = {
        tone: "error",
        text: "この利用者には警報の定義を適用する権限がありません。ログアウトして、権限のある人でログインしてください。",
        problems: new Map(),
      };
      return;
    }
    confirm = {
      status,
      file: fileId,
      generation: session.generation,
      takeover,
      diff: alarmApplyDiffOf(status),
    };
  }

  async function send() {
    const pending = confirm;
    confirm = null;
    if (!pending || applying) return;
    // 確認の後に「名前を付けて保存」などで読み先が替わったら送らない（前のファイルの
    // 定義を送らない。#550 Codex）。
    if (pending.file !== fileId) {
      message = {
        tone: "error",
        text: "確認の後に開いている Project が替わりました。確かめ直してから、もう一度押してください。",
        problems: new Map(),
      };
      void read();
      return;
    }
    const sending = pending.status.sending;
    if (!sending) return;
    const shown = pending.status.definitions;
    // 応答を待つ間に、表示している読み先・接続・Hub が替わったら、結果を出さない。
    const stillShown = () =>
      fileId === pending.file &&
      (!status ||
        (status.definitions.connectionId === shown.connectionId &&
          status.definitions.hubId === shown.hubId));
    applying = true;
    // 送ったときの保存の世代。待つ間に保存し直したら、行の印は古い版のものになる。
    const savesAtSend = saves;
    onproblems(new Map());
    const request = {
      fileId: pending.file,
      definitions: shown,
      projectId: sending.projectId,
      hash: sending.hash,
      generation: pending.generation,
    };
    let next: AlarmApplyMessage;
    try {
      const outcome: AlarmApplyOutcome = pending.takeover
        ? await port.takeover(request)
        : await port.apply(request);
      next = alarmApplyOutcomeMessage(outcome, {
        connectionId: shown.connectionId,
        hubId: shown.hubId,
      });
    } catch (error) {
      next = alarmApplyErrorMessage(error, sending);
      const code = alarmErrorCode(error);
      if (code === "alarm_session_changed") await sessionView.read();
    } finally {
      applying = false;
    }
    if (stillShown()) {
      if (saves !== savesAtSend && next.problems.size) {
        // 保存し直した後の古い答え: 印は付けず、送った版の誤りと分けて出す（#550 オーナー）。
        message = {
          ...next,
          text: `${next.text}（送った後に保存し直したため、行の印は付けません。もう一度確かめてください）`,
          problems: new Map(),
        };
        onproblems(new Map());
      } else {
        message = next;
        onproblems(next.problems);
      }
    }
    // どの結果の後も読み直す（自動で送り直さない）。
    void read();
  }

  function time(ms: number): string {
    return new Date(ms).toLocaleString("ja-JP");
  }
  function count(value: number | null): string {
    return value === null ? "—" : String(value);
  }
</script>

<section class="alarm-server" aria-label="警報サーバー" data-alarm-server-apply>
  <h3>警報サーバー</h3>
  {#if sessionPort && session}
    <div class="row" data-alarm-session>
      <span role="status">{alarmSessionText(session)}</span>
      <button
        type="button"
        disabled={sessionView.logoutBusy}
        onclick={() => sessionView.logout()}>ログアウト</button
      >
    </div>
  {/if}
  {#if unsaved}
    <p class="hint" data-alarm-apply-unsaved>
      保存していない変更があります。適用するのは保存した Project の定義です。
    </p>
  {/if}
  {#if provisional}
    <p class="notice" role="note" data-alarm-apply-provisional>
      警報の元が暫定 Engine
      のため、警報サーバーへは適用できません（二重の判定になるため）。server
      の設定で警報の元を「警報サーバー」へ切り替えてから適用してください。
    </p>
  {/if}
  {#if fileId === null}
    <p class="hint">{alarmApplyRefusalText("unknownFile")}</p>
  {:else if statusIssue}
    <p class="notice" role="alert">{statusIssue}</p>
  {:else if status && statusFile === fileId}
    <dl class="facts">
      <dt>適用先の Hub</dt>
      <dd data-alarm-apply-hub>{shownHub}</dd>
      {#if applied}
        <dt>適用済み</dt>
        <dd data-alarm-apply-applied>
          Project {applied.projectId} · revision {applied.revision} · hash
          <code>{applied.hash}</code>
        </dd>
        <dt>適用した人・時刻</dt>
        <dd>{applied.appliedBy ?? "不明"} · {time(applied.appliedAtMs)}</dd>
      {/if}
      {#if status.comparison}
        <dt>保存した Project と</dt>
        <dd data-alarm-apply-comparison={status.comparison}>
          {alarmComparisonText(status.comparison)}
        </dd>
      {/if}
    </dl>
    {#if status.refusal}
      <p class="notice" role="note" data-alarm-apply-refusal={status.refusal}>
        {alarmApplyRefusalText(status.refusal)}
      </p>
    {/if}
    {#if status.excluded.length}
      <div data-alarm-apply-excluded>
        <p class="hint">
          次の定義は、警報サーバー未対応のため適用しません（上下限の警報）。
        </p>
        <ul>
          {#each status.excluded as row (row.index)}
            <li>{alarmExcludedText(row)}</li>
          {/each}
        </ul>
      </div>
    {/if}
  {:else}
    <p class="hint">警報サーバーの適用を読み込み中です。</p>
  {/if}
  <div class="row">
    <button
      type="button"
      disabled={!!blocked || applying}
      title={blocked ?? undefined}
      onclick={press}
      >{takeover
        ? "別の Project から引き継いで適用"
        : "警報サーバーへ適用"}</button
    >
    <button type="button" disabled={reading || applying} onclick={() => read()}
      >読み直す</button
    >
  </div>
  {#if message}
    <p
      class="notice {message.tone}"
      role={message.tone === "error" ? "alert" : "status"}
      data-alarm-apply-message={message.tone}
    >
      {message.text}
    </p>
  {/if}
</section>

<AlarmServerLogin
  open={loginOpen}
  port={sessionPort}
  connectionId={loginConnection}
  need="define"
  user={session?.username ?? ""}
  onlogin={() => sessionView.read()}
  onclose={closeLogin}
  onerror={(code) => {
    if (code !== "alarm_connection_changed") return;
    // 小窓を開いた後に接続が変わった。パスワードを捨てて閉じ、読み直す。
    closeLogin();
    message = {
      tone: "error",
      text: alarmApplyErrorCodeText(code),
      problems: new Map(),
    };
  }}
>
  定義の適用は、警報サーバーにログインした人の名前で記録します。ログインの後、もう一度「警報サーバーへ適用」を押してください。
</AlarmServerLogin>

<Modal
  open={!!confirm}
  title={confirm?.takeover
    ? "別の Project から引き継ぎますか"
    : "警報サーバーへ適用しますか"}
  width="480px"
  onclose={() => (confirm = null)}
>
  {#if confirm}
    {@const diff = confirm.diff}
    {@const state = confirm.status.definitions.state}
    <div class="confirm" data-alarm-apply-confirm>
      {#if confirm.takeover && state.kind === "applied"}
        <p>
          今は別の Project（{state.projectId}）の revision {state.revision} が適用されています。引き継ぐと、今の回はすべて終わります。
        </p>
      {/if}
      <p>
        送る定義 {diff.sent} 件（Hub {confirm.status.definitions.hubId}{confirm
          .status.revision !== null
          ? `、revision ${confirm.status.revision}`
          : ""}）。
      </p>
      {#if !diff.takeover}
        <p data-alarm-apply-diff>
          追加 {count(diff.added)}・変更 {count(diff.changed)}・削除 {count(
            diff.removed,
          )}
        </p>
        {#if (diff.changed ?? 0) + (diff.removed ?? 0) > 0}
          <p class="hint">
            変更・削除した警報の発生中の回は終わります（終える規則は警報サーバーのまま）。終えた回の数は適用の結果に出します。
          </p>
        {/if}
      {/if}
      {#if confirm.status.excluded.length}
        <p class="hint">
          警報サーバー未対応のため適用しない定義 {confirm.status.excluded
            .length} 件:
          {confirm.status.excluded.map(alarmExcludedText).join("、")}
        </p>
      {/if}
      <div class="row">
        <button type="button" onclick={send}
          >{confirm.takeover ? "引き継いで適用" : "適用"}</button
        >
        <button type="button" onclick={() => (confirm = null)}
          >キャンセル</button
        >
      </div>
    </div>
  {/if}
</Modal>

<style>
  .alarm-server {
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
  ul {
    margin: 0;
    padding-left: 1.2rem;
    font-size: 12px;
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
  .confirm {
    display: grid;
    gap: 0.75rem;
  }
  .confirm p {
    margin: 0;
  }
</style>
