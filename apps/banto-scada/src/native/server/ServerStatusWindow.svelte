<script lang="ts">
  import { untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import ServerLanSection from "./ServerLanSection.svelte";
  import ServerDiscovery from "./ServerDiscovery.svelte";
  import PairingApprovalSection from "./PairingApprovalSection.svelte";
  import PairingRequestSection from "./PairingRequestSection.svelte";
  import { revocationText } from "./pairing-approval";
  import { SAVE_HELD_TEXT } from "./pairing-request";
  import {
    dateTimeText,
    draftOf,
    draftReadFrom,
    savedSettingChanged,
    terminalOf,
    EMPTY_DRAFT,
    expiryText,
    listenErrorText,
    hubLinkText,
    MAX_TERMINAL_NAME_CHARS,
    modeText,
    needsRegistration,
    operationErrorText,
    revokeCheckedText,
    revokeOutcomeUnknown,
    registrationIssue,
    sortTerminals,
    terminalStateText,
    phaseText,
    RELAY_RECORDS_SHOWN,
    relayOutcomeText,
    relayValueText,
    serverReasonText,
    settingErrorText,
    settingFromDraft,
    uptimeText,
    wantsFingerprint,
    writerText,
    type ConnectionDraft,
    type ConnectionSetting,
    type IssuedCode,
    type RelayRecord,
    type ServerHost,
    type ServerSettingsHost,
    type TerminalInfo,
    type TerminalServerStatus,
  } from "./server-status";

  /**
   * server の状態の窓（scada-server core 設計 §3 の 12、S9b-2b）。今の状態は読むだけ。
   * Editor では `settings` を渡し、接続の設定（§3 の 4）を変えられる。保存は次の起動から
   * 効き、実行中の端末は切り替えない。
   *
   * S9b-3b2（§3 の 6・12）: server の端末では登録した端末と接続の数を出し、Editor では
   * 登録の符号を出し、端末を失効させられる。共有の端末（Editor）は未登録・失効のとき
   * 符号と名前で登録する。
   *
   * S9b-4b2（§3 の 5、§5.1）: server の端末では LAN の待ち受けと証明書の指紋の欄
   * （`ServerLanSection`）。共有の端末の接続の設定に証明書の指紋を入れる。
   *
   * S9b-5c（§6 の 7）: server が今 Hub へ書けるか（共有の端末も server の答え）と、
   * server の端末では中継の記録（`relay.db`）の新しい行を読むだけで出す。
   */
  let {
    open,
    status,
    statusError,
    host,
    changes,
    settings,
    onclose,
    onrefresh,
    focusFallback,
  }: {
    open: boolean;
    status: TerminalServerStatus | null;
    /** `server_status` の IPC が失敗したときの文。 */
    statusError: string | null;
    host: ServerHost;
    /** host の変化の知らせの回数。変わると端末の一覧を読み直す。 */
    changes: number;
    settings?: ServerSettingsHost;
    onclose: () => void;
    onrefresh: () => void;
    focusFallback?: () => HTMLElement | null | undefined;
  } = $props();

  /** Bumped by 「状態を読み直す」 so the pairing section reads its list again (#530 Codex). */
  let pairingReloads = $state(0);
  let draft = $state<ConnectionDraft>({ ...EMPTY_DRAFT });
  /** 保存済みの接続先（読めた・保存できたもの）。候補の「登録済み」の印に使う。 */
  let stored = $state.raw<ConnectionSetting | undefined>(undefined);
  /**
   * 保存した設定の読込み（#484 オーナー）: 読み終えるまで欄も保存も使えない
   * （古い下書き・既定のまま保存して、共有の設定をローカルで上書きしないため）。
   * 読めなかったときは `mode` を null にし、選び直すまで保存しない。
   */
  let loading = $state(false);
  let loadIssue = $state<string | null>(null);
  let saveIssue = $state<string | null>(null);
  let saved = $state(false);
  let busy = $state(false);
  /**
   * 承認の申し込みが続いている（#532 Codex）: 手での保存と、申し込みを終わらせる
   * 切り替え（server の選択）を止める。登録できた後は読み直し（`loading`）が止める。
   */
  let pairingHolds = $state(false);
  /** 手での保存を host が `saved_setting_changed` で断った: 読み直しの導線を出す。 */
  let staleSave = $state(false);
  /** 読込みの世代。閉じる・開き直す・保存の開始で進め、古い読込みの応答は採らない。 */
  let generation = 0;
  /**
   * 送信中の保存。開き直したときの読込みはこれの完了を待ってから読む（保存の確定より
   * 先に古い設定を読んで下書きに入れないため、#484 オーナー）。
   */
  let pendingSave: Promise<unknown> | null = null;

  const reason = $derived(status ? serverReasonText(status) : null);
  const listenIssue = $derived(status ? listenErrorText(status) : null);
  /** server には届くが、server から Hub に届かない理由（§3.3）。 */
  const hubIssue = $derived(hubLinkText(status));
  const server = $derived(status?.server);
  const embedded = $derived(status?.state === "embedded");
  const writer = $derived(server ? writerText(server.writer) : null);

  // 中継の記録（server の端末だけ、読むだけ。S9b-5c）。
  let relayRecords = $state.raw<RelayRecord[] | null>(null);
  let relayIssue = $state<string | null>(null);
  let relayGeneration = 0;
  async function loadRelayRecords() {
    const mine = ++relayGeneration;
    try {
      const rows = await host.relayRecords(RELAY_RECORDS_SHOWN);
      if (mine !== relayGeneration) return;
      relayRecords = rows;
      relayIssue = null;
    } catch (error) {
      if (mine !== relayGeneration) return;
      relayIssue = operationErrorText("list", error);
    }
  }

  // 登録した端末（server の端末だけ）。
  let terminals = $state.raw<TerminalInfo[] | null>(null);
  let terminalsIssue = $state<string | null>(null);
  let terminalsGeneration = 0;
  let issued = $state.raw<{ code: IssuedCode; at: number } | null>(null);
  let issueIssue = $state<string | null>(null);
  let issuing = $state(false);
  /** 失効の確かめ中の端末と、失効の送信中・誤り。 */
  let confirming = $state<string | null>(null);
  let revoking = $state(false);
  let revokeIssue = $state<string | null>(null);
  /**
   * 直前の失効の答えの文（#527 オーナー: 記録に残せたか、残せなかったなら起動時に
   * 補えると確かめられたか。段階 3 A3）。
   */
  let revokeDone = $state<{ id: string; name: string; text: string } | null>(
    null,
  );
  /**
   * 失効の答えを確かめられなかったとき、読み直した一覧で見た状態の文
   * （#530 オーナー: 成否を断定せず、もう一度の失効も促さない）。文は、失効を
   * 試みた後に読んで画面に出した一覧から作り、古い読みの答えでは断定しない。
   */
  let revokeChecked = $state<{
    id: string;
    name: string;
    /** この世代以降の一覧を出したときだけ、その一覧で状態を言う。 */
    after: number;
  } | null>(null);
  /** 画面に出している一覧を読んだ世代。 */
  let terminalsShownGeneration = $state(0);
  const revokeCheckedShown = $derived(
    revokeChecked
      ? revokeCheckedText(
          revokeChecked.name,
          revokeChecked.id,
          terminalsShownGeneration >= revokeChecked.after ? terminals : null,
        )
      : null,
  );

  // 共有の端末の登録の欄。
  let enrollCode = $state("");
  let enrollName = $state("");
  let enrolling = $state(false);
  let enrollIssue = $state<string | null>(null);
  let enrolled = $state<string | null>(null);
  // 登録が済んだら欄を閉じる（成功の文は欄の外に残す。登録済みの端末の
  // 登録し直しは host も拒む、#487 オーナー）。
  const showRegistration = $derived(
    settings !== undefined && enrolled === null && needsRegistration(status),
  );

  $effect(() => {
    // 登録した後に失効したら成功の表示をやめ、欄を戻す（再登録の案内に従えるように、
    // #487 Codex）。接続を始めるまでの間は表示を保ち、二重の送信を防ぐ。
    if (
      enrolled !== null &&
      status?.reason === "unknown_terminal" &&
      status.terminalId === enrolled
    )
      untrack(() => (enrolled = null));
  });

  $effect(() => {
    // 開いている間、server の端末なら一覧を読む。知らせのたびに読み直す。
    void changes;
    if (!open || !embedded) {
      terminalsGeneration += 1;
      relayGeneration += 1;
      return;
    }
    untrack(() => {
      void loadTerminals();
      void loadRelayRecords();
    });
  });

  /**
   * 窓を閉じるたびに進む世代（#530 オーナー）。閉じる前に始めた操作の答えは
   * 開き直した画面に書き戻さない（操作そのものは取り消さない）。
   */
  let shownWindow = 0;

  $effect(() => {
    if (open) return;
    // 閉じたら符号・確かめ・入力を捨てる（符号を画面に残さない）。
    untrack(() => {
      shownWindow += 1;
      issued = null;
      issueIssue = null;
      confirming = null;
      revokeIssue = null;
      revokeDone = null;
      revokeChecked = null;
      enrollCode = "";
      enrollIssue = null;
      enrolled = null;
    });
  });

  async function loadTerminals() {
    const mine = ++terminalsGeneration;
    try {
      const list = await host.terminals();
      if (mine !== terminalsGeneration) return;
      terminals = sortTerminals(list);
      terminalsShownGeneration = mine;
      terminalsIssue = null;
    } catch (error) {
      if (mine !== terminalsGeneration) return;
      terminalsIssue = operationErrorText("list", error);
    }
  }

  async function issueCode() {
    if (!settings || issuing) return;
    issuing = true;
    issueIssue = null;
    try {
      const code = await settings.issueCode();
      if (open) issued = { code, at: Date.now() };
    } catch (error) {
      issueIssue = operationErrorText("issue", error);
    } finally {
      issuing = false;
    }
  }

  async function revoke(id: string) {
    if (!settings || revoking) return;
    revoking = true;
    revokeIssue = null;
    revokeDone = null;
    revokeChecked = null;
    const name = terminals?.find((t) => t.id === id)?.name ?? id;
    const asked = shownWindow;
    try {
      const answer = await settings.revoke(id);
      // 閉じた後の答えは出さない。開き直した画面は今の一覧を読み直している。
      if (asked !== shownWindow) return;
      revokeDone = { id, name, text: revocationText(answer) };
      confirming = null;
      void loadTerminals();
    } catch (error) {
      if (asked !== shownWindow) return;
      if (!revokeOutcomeUnknown(error)) {
        revokeIssue = operationErrorText("revoke", error);
        return;
      }
      // 答えを確かめられない: 一覧を読み直して、この端末の状態を出す。
      confirming = null;
      const mine = ++terminalsGeneration;
      revokeChecked = { id, name, after: mine };
      try {
        const list = await host.terminals();
        if (mine === terminalsGeneration) {
          terminals = sortTerminals(list);
          terminalsShownGeneration = mine;
          terminalsIssue = null;
        }
      } catch {
        // 読めなければ、後から出る新しい一覧で言う。それまでは断定しない。
      }
    } finally {
      revoking = false;
    }
  }

  async function register(event: SubmitEvent) {
    event.preventDefault();
    if (!settings || enrolling) return;
    enrolled = null;
    const issue = registrationIssue(enrollCode, enrollName);
    if (issue) {
      enrollIssue = issue;
      return;
    }
    enrolling = true;
    enrollIssue = null;
    const attempt = { name: enrollName.trim(), atMs: Date.now() };
    try {
      const { terminalId } = await settings.register(
        enrollCode.trim(),
        enrollName.trim(),
      );
      enrolled = terminalId;
      enrollCode = "";
      onrefresh();
    } catch (error) {
      enrollIssue = operationErrorText("register", error, attempt);
    } finally {
      enrolling = false;
    }
  }

  // 開くたびに状態と保存した設定を読み直す。
  $effect(() => {
    if (!open) {
      generation += 1;
      return;
    }
    untrack(() => {
      onrefresh();
      void loadSetting();
    });
  });

  async function loadSetting() {
    if (!settings) return;
    const mine = ++generation;
    loading = true;
    loadIssue = null;
    try {
      // `undefined` when no save was in flight; else its error or null.
      const before = pendingSave
        ? await pendingSave.then(
            () => null,
            (error: unknown) => error ?? "failed",
          )
        : undefined;
      if (mine !== generation) return;
      saved = false;
      staleSave = false;
      saveIssue =
        before === undefined || before === null
          ? null
          : `前回の保存は失敗しました: ${settingErrorText(before)}`;
      const view = await settings.get();
      if (mine !== generation) return;
      draft = draftOf(view);
      stored = view.setting;
      loadIssue = view.error ? settingErrorText(view.error) : null;
    } catch (error) {
      if (mine !== generation) return;
      draft = { ...EMPTY_DRAFT };
      stored = undefined;
      loadIssue = settingErrorText(error);
    } finally {
      if (mine === generation) loading = false;
    }
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!settings || busy || loading) return;
    // Enter in a field submits too; the reason is shown by the button.
    if (pairingHolds) return;
    saved = false;
    staleSave = false;
    const built = settingFromDraft(draft);
    if ("issue" in built) {
      saveIssue = built.issue;
      return;
    }
    // A read still in flight must not overwrite what is saved now.
    generation += 1;
    const opened = generation;
    busy = true;
    saveIssue = null;
    const request = settings.set(built.setting, draftReadFrom(draft));
    pendingSave = request;
    try {
      await request;
      // Closed (or reopened, whose read waits for this save) meanwhile: the
      // read shows the stored setting instead.
      if (opened !== generation) return;
      saved = true;
      stored = built.setting;
      // The draft is now made from what was saved (the next save names it).
      draft.terminal = terminalOf(built.setting);
      loadIssue = null;
    } catch (error) {
      if (opened !== generation) return;
      saveIssue = settingErrorText(error);
      staleSave = savedSettingChanged(error);
    } finally {
      if (pendingSave === request) pendingSave = null;
      busy = false;
    }
  }
</script>

<Modal {open} title="server の状態" width="560px" {onclose} {focusFallback}>
  <div class="server-status" data-server-status-window>
    {#if statusError}
      <p class="notice" role="alert">{statusError}</p>
    {/if}
    {#if status}
      <dl>
        <dt>起動のモード</dt>
        <dd data-server-mode>{modeText(status.mode)}</dd>
        {#if status.target}
          <dt>接続先</dt>
          <dd data-server-target>{status.target.url}</dd>
          <dt>接続先の serviceId</dt>
          <dd class="id">{status.target.serviceId}</dd>
        {/if}
        {#if server}
          <dt>serviceId</dt>
          <dd class="id" data-server-service-id>{server.serviceId}</dd>
          <dt>instanceId</dt>
          <dd class="id" data-server-instance-id>{server.instanceId}</dd>
          <dt>版</dt>
          <dd>{server.version}</dd>
          <dt>起動からの経過</dt>
          <dd>{uptimeText(server.uptimeMs)}</dd>
          <dt>フェーズ</dt>
          <dd>{phaseText(server.phase)}</dd>
          <dt>待ち受け</dt>
          <dd data-server-listen>
            {server.listen.length
              ? server.listen.join("、")
              : "なし（この端末の中だけ）"}
          </dd>
          {#if writer}
            <dt>書込み</dt>
            <dd data-server-writer={server.writer ?? "unknown"}>
              {writer.text}
            </dd>
          {/if}
        {/if}
      </dl>
      {#if reason}
        <p class="notice" role="status" data-server-reason>{reason}</p>
        {#if status.message}<p class="detail">{status.message}</p>{/if}
      {/if}
      {#if hubIssue}
        <p class="notice" role="status" data-server-hub-reason>{hubIssue}</p>
      {/if}
      {#if listenIssue}
        <p class="notice" role="status" data-server-listen-issue>
          {listenIssue}
        </p>
        {#if status.listenError}<p class="detail">
            {status.listenError.message}
          </p>{/if}
      {/if}
    {/if}
    <div class="actions">
      <button
        type="button"
        onclick={() => {
          onrefresh();
          if (embedded) {
            void loadTerminals();
            void loadRelayRecords();
            pairingReloads += 1;
          }
        }}
        data-server-refresh>状態を読み直す</button
      >
    </div>

    {#if embedded && status?.lan}
      <ServerLanSection
        {open}
        lan={status.lan}
        phase={server?.phase}
        {settings}
        {onrefresh}
      />
    {/if}

    {#if embedded}
      <PairingApprovalSection
        {open}
        {host}
        {settings}
        changes={changes + pairingReloads}
      />

      <section class="part" data-server-terminals>
        <h3>登録した端末</h3>
        {#if revokeDone}<p class="notice" role="status" data-server-revoke-done>
            「{revokeDone.name}」を{revokeDone.text}
          </p>{/if}
        {#if revokeChecked}<p
            class="notice"
            role="status"
            data-server-revoke-checked
          >
            {revokeCheckedShown}
          </p>{/if}
        {#if terminalsIssue}<p class="notice" role="alert">
            {terminalsIssue}
          </p>{/if}
        {#if terminals === null}
          {#if !terminalsIssue}<p role="status">読んでいます…</p>{/if}
        {:else if terminals.length === 0}
          <p class="detail" data-server-terminals-empty>
            登録した端末はありません。
          </p>
        {:else}
          <table>
            <thead>
              <tr>
                <th scope="col">名前</th>
                <th scope="col">状態</th>
                <th scope="col">登録</th>
                {#if settings}<th scope="col"
                    ><span class="visually-hidden">操作</span></th
                  >{/if}
              </tr>
            </thead>
            <tbody>
              {#each terminals as terminal (terminal.id)}
                <tr
                  data-server-terminal={terminal.id}
                  data-connected={terminal.connections > 0}
                  data-revoked={terminal.revokedAtMs != null}
                >
                  <td>
                    <span>{terminal.name}</span>
                    <span class="detail id">{terminal.id}</span>
                  </td>
                  <td data-server-terminal-state
                    >{terminalStateText(terminal)}</td
                  >
                  <td>{dateTimeText(terminal.registeredAtMs)}</td>
                  {#if settings}
                    <td>
                      {#if terminal.revokedAtMs == null && confirming !== terminal.id}
                        <button
                          type="button"
                          onclick={() => {
                            confirming = terminal.id;
                            revokeIssue = null;
                          }}
                          data-server-revoke>失効</button
                        >
                      {/if}
                    </td>
                  {/if}
                </tr>
                {#if confirming === terminal.id}
                  <tr class="confirm">
                    <td colspan="4" data-server-revoke-confirm>
                      <p>
                        「{terminal.name}」を失効させます。この端末の鍵は使えなくなり、新しい符号で登録し直すまで接続できません。取り消せません。
                      </p>
                      {#if revokeIssue}<p class="notice" role="alert">
                          {revokeIssue}
                        </p>{/if}
                      <div class="actions">
                        <button
                          type="button"
                          class="danger"
                          disabled={revoking}
                          onclick={() => void revoke(terminal.id)}
                          data-server-revoke-yes>失効させる</button
                        >
                        <button
                          type="button"
                          disabled={revoking}
                          onclick={() => {
                            confirming = null;
                            revokeIssue = null;
                          }}>やめる</button
                        >
                      </div>
                    </td>
                  </tr>
                {/if}
              {/each}
            </tbody>
          </table>
        {/if}
      </section>

      {#if settings}
        <section class="part" data-server-enrollment>
          <h3>登録の符号</h3>
          <p class="detail">
            共有の端末を登録するときに、その端末の Editor で入れる符号です。1
            回だけ使え、10 分で切れます。新しく出すと前の符号は使えません。5
            回誤ると使えなくなります。
          </p>
          {#if issueIssue}<p class="notice" role="alert">{issueIssue}</p>{/if}
          {#if issued}
            <p class="code" data-server-code>{issued.code.code}</p>
            <p class="detail" data-server-code-expiry>
              {expiryText(issued.at, issued.code.expiresInSecs)}
            </p>
          {/if}
          <div class="actions">
            <button
              type="button"
              disabled={issuing}
              onclick={() => void issueCode()}
              data-server-issue-code
              >{issued ? "符号を出し直す" : "登録の符号を出す"}</button
            >
          </div>
        </section>
      {/if}

      <section class="part" data-server-relay-records>
        <h3>書込みの中継の記録</h3>
        <p class="detail">
          この server が Hub へ中継した書込みの新しい {RELAY_RECORDS_SHOWN}
          件まで（読むだけ）。「結果不明」の行は送り直しません。現在値で確かめてください。
        </p>
        {#if relayIssue}<p class="notice" role="alert">{relayIssue}</p>{/if}
        {#if relayRecords === null}
          {#if !relayIssue}<p role="status">読んでいます…</p>{/if}
        {:else if relayRecords.length === 0}
          <p class="detail" data-server-relay-empty>
            中継した書込みはありません。
          </p>
        {:else}
          <table>
            <thead>
              <tr>
                <th scope="col">時刻</th>
                <th scope="col">端末・利用者</th>
                <th scope="col">書込先・値</th>
                <th scope="col">結果</th>
              </tr>
            </thead>
            <tbody>
              {#each relayRecords as record (record.id)}
                <tr
                  data-server-relay-record={record.id}
                  data-outcome={record.outcome}
                >
                  <td>{dateTimeText(record.requestedAtMs)}</td>
                  <td>
                    <span>{record.terminal.name}</span>
                    <span class="detail">{record.user}</span>
                  </td>
                  <td>
                    <span>{record.target}</span>
                    <span class="detail">{relayValueText(record.value)}</span>
                  </td>
                  <td data-server-relay-outcome
                    >{relayOutcomeText(record)}{record.auditId != null
                      ? `・監査 ${record.auditId}`
                      : ""}</td
                  >
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </section>
    {/if}

    {#if enrolled}
      <p role="status" data-server-registered>
        登録しました（端末の id {enrolled}）。server へ接続します。
      </p>
    {/if}
    {#if showRegistration}
      <form class="part" onsubmit={register} data-server-register>
        <h3>この端末を登録する</h3>
        <p class="detail">
          server の端末の「server
          の状態」の窓で出した登録の符号と、この端末の名前（server
          の一覧と記録に出ます）を入れます。
        </p>
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">登録の符号</span><input
            class="banto-field-control id"
            type="text"
            spellcheck="false"
            autocomplete="off"
            placeholder="ABCD-EFGH-JKLM"
            bind:value={enrollCode}
            disabled={enrolling}
            data-server-register-code
          /></label
        >
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">この端末の名前</span><input
            class="banto-field-control"
            type="text"
            maxlength={MAX_TERMINAL_NAME_CHARS}
            placeholder="例: 2 号機の操作端末"
            bind:value={enrollName}
            disabled={enrolling}
            data-server-register-name
          /></label
        >
        {#if enrollIssue}<p
            class="notice"
            role="alert"
            data-server-register-issue
          >
            {enrollIssue}
          </p>{/if}

        <div class="actions">
          <button type="submit" disabled={enrolling} data-server-register-submit
            >{enrolling ? "登録しています…" : "登録"}</button
          >
        </div>
      </form>
    {/if}

    {#if settings}
      <form class="setting" onsubmit={save} data-server-setting>
        <h3>接続の設定（次の起動から）</h3>
        {#if loadIssue}<p class="notice" role="alert" data-server-setting-issue>
            {loadIssue}
          </p>{/if}
        {#if loading}<p role="status" data-server-setting-loading>
            保存した設定を読んでいます…
          </p>{/if}
        <fieldset disabled={loading || busy || pairingHolds}>
          <legend>server</legend>
          <label
            ><input
              type="radio"
              name="server-mode"
              value="local"
              bind:group={draft.mode}
              data-server-mode-local
            />{modeText("local")}</label
          >
          <label
            ><input
              type="radio"
              name="server-mode"
              value="shared"
              bind:group={draft.mode}
              data-server-mode-shared
            />{modeText("shared")}</label
          >
        </fieldset>
        {#if draft.mode === "shared"}
          {#if open && settings.discovery}
            <ServerDiscovery
              host={settings.discovery}
              firewall={settings.firewall}
              saved={stored}
              disabled={loading || busy || pairingHolds}
              onchoose={(url) => {
                draft.url = url;
                saved = false;
              }}
            />
          {/if}
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">接続先の URL</span><input
              class="banto-field-control"
              type="text"
              spellcheck="false"
              placeholder="https://192.168.0.10:8740"
              bind:value={draft.url}
              disabled={loading || busy || pairingHolds}
              data-server-url
            /></label
          >
          {#if open && settings.pairing}
            <PairingRequestSection
              {open}
              host={settings.pairing}
              url={draft.url}
              disabled={loading || busy}
              onregistered={() => {
                onrefresh();
                void loadSetting();
              }}
              onholding={(holding) => (pairingHolds = holding)}
            />
          {/if}
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">接続先の serviceId</span><input
              class="banto-field-control id"
              type="text"
              spellcheck="false"
              bind:value={draft.serviceId}
              disabled={loading || busy || pairingHolds}
              data-server-service-id-input
            /></label
          >
          {#if draft.terminal}<p class="detail" data-server-setting-terminal>
              承認で登録した端末の id: <span class="id"
                >{draft.terminal.terminalId}</span
              >
            </p>{/if}
          {#if wantsFingerprint(draft.url)}
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label"
                >接続先の証明書の指紋（SHA-256）</span
              ><input
                class="banto-field-control id"
                type="text"
                spellcheck="false"
                autocomplete="off"
                placeholder="AB:CD:…（32 組）"
                bind:value={draft.certificateFingerprint}
                disabled={loading || busy || pairingHolds}
                data-server-fingerprint-input
              /></label
            >
            <p class="detail" data-server-fingerprint-note>
              https:// の接続先は、server の計算機の実際の IP
              アドレスとポート・serviceId・証明書の指紋を入れます。0.0.0.0・::
              は待ち受けのアドレスなので入れません（server
              の状態の窓の上部に出ていても、接続先には使えません）。指紋が違う
              server には何も送りません。
            </p>
          {/if}
          <p class="detail" data-server-shared-note>
            共有の端末は server
            を自分では起動しません。接続先に届かないときは「未接続」と出します。この版では、機器への書込みはこの端末から
            Hub へ直接送る今の経路のままで、server
            の状態とは連動しません（未接続でも書込みは止まりません）。
          </p>
        {/if}
        {#if saveIssue}<p class="notice" role="alert" data-server-save-issue>
            {saveIssue}
          </p>{/if}
        {#if staleSave}<div class="actions">
            <button
              type="button"
              disabled={busy || loading}
              onclick={() => void loadSetting()}
              data-server-setting-reload>保存した設定を読み直す</button
            >
          </div>{/if}
        {#if pairingHolds}<p class="detail" data-server-save-held>
            {SAVE_HELD_TEXT}
          </p>{/if}
        {#if saved}<p role="status" data-server-saved>
            保存しました。次の起動から使います（今の端末は切り替えません）。
          </p>{/if}
        <div class="actions">
          <button
            type="submit"
            disabled={busy || loading || pairingHolds || draft.mode === null}
            data-server-save>保存</button
          >
        </div>
      </form>
    {/if}
  </div>
</Modal>

<style>
  .server-status {
    display: grid;
    gap: 0.75rem;
    color: var(--banto-text);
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
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.85rem;
  }
  th,
  td {
    padding: 0.3rem 0.4rem;
    border-bottom: 1px solid var(--banto-border);
    text-align: left;
    vertical-align: top;
  }
  th {
    color: var(--banto-text-muted);
    font-weight: normal;
  }
  td > .detail {
    display: block;
    font-size: 0.75rem;
  }
  .confirm p {
    margin: 0 0 0.4rem;
  }
  .code {
    margin: 0;
    font-family: var(--banto-font-mono, monospace);
    font-size: 1.4rem;
    letter-spacing: 0.08em;
    user-select: all;
  }
  .danger {
    color: var(--banto-danger, #b91c1c);
  }
  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
  .setting {
    display: grid;
    gap: 0.5rem;
    padding-top: 0.75rem;
    border-top: 1px solid var(--banto-border);
  }
  .setting h3 {
    margin: 0;
    font-size: 0.95rem;
  }
  fieldset {
    display: grid;
    gap: 0.25rem;
    margin: 0;
    padding: 0.4rem 0.6rem;
    border: 1px solid var(--banto-border);
  }
  fieldset label {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
  }
</style>
