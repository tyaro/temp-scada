<script lang="ts">
  import {
    automationWarnings,
    MAX_AUTOMATIONS,
    missingDoneId,
    newAutomation,
    newBatchHandshake,
    type Automation,
  } from "../automations";
  import {
    batchSignalSheet,
    batchSignalSheetFileName,
    isBatchRecord,
  } from "../batch-signal-sheet";
  import { downloadBlob } from "../download";
  import { newId } from "../editor/model-helpers";
  import type { EditCommand } from "../editor";
  import type { Project } from "../project";
  import { triggerText } from "../../native/automation/automations";
  import type { createDraftGuard } from "./drafts.svelte";
  import { automationFormValues } from "./forms/automation-form";
  import { appendBatchValue, MAX_BATCH_VALUES } from "./forms/batch-values";

  /** 作業タブ「自動の処理」（S10b A3-3）。一覧で追加・複製・削除・有効の切替、選んだ行を詳細で編集する。 */
  let {
    project,
    generation,
    drafts,
    disabled,
    tagNames = [],
    hubTags = null,
    oncommand,
    onsubmit,
  }: {
    project: Project;
    generation: number;
    drafts: ReturnType<typeof createDraftGuard>;
    disabled: boolean;
    /** 入力候補（タグ一覧の外部名）。 */
    tagNames?: readonly string[];
    /** Hub から読んだタグ一覧。読めていない・サンプルの候補なら null。 */
    hubTags?: readonly { externalName: string; type: string }[] | null;
    oncommand: (command: EditCommand) => boolean;
    onsubmit: (event: SubmitEvent) => void;
  } = $props();

  const automations = $derived(project.automations ?? []);
  let selectedId = $state<string | null>(null);
  const selected = $derived(
    automations.find((row) => row.id === selectedId) ?? null,
  );
  const full = $derived(automations.length >= MAX_AUTOMATIONS);
  const listId = `automation-tags-${Math.random().toString(36).slice(2)}`;
  /** 一覧に出す知らせ（処理の id ごと）: 書込先がある処理の合図・済んだ番号の無いバッチ記録。 */
  const warnings = $derived.by(() => {
    const names = new Map(automations.map((row) => [row.id, row.name]));
    const out = new Map<string, string[]>();
    for (const row of automationWarnings(automations)) {
      const to =
        row.triggeredAutomationId === row.automationId
          ? "この処理自身"
          : `「${names.get(row.triggeredAutomationId)}」`;
      out.set(row.automationId, [
        ...(out.get(row.automationId) ?? []),
        `${row.tag} に書くと、${to}の合図になります。`,
      ]);
    }
    for (const row of automations) {
      const text = missingDoneId(row, hubTags);
      if (text) out.set(row.id, [...(out.get(row.id) ?? []), text]);
    }
    return out;
  });

  /** 未適用の入力があれば先に確定してから行う（drafts.allow は確定待ちのとき後で呼ぶ）。 */
  function guard(action: () => unknown) {
    if (drafts.allow(action)) action();
  }
  function add(make: (rows: readonly Automation[], id: string) => Automation) {
    guard(() => {
      const automation = make(project.automations ?? [], newId());
      if (oncommand({ type: "add-automation", automation }))
        selectedId = automation.id;
    });
  }
  /** 入力中の変更を確定してから、確定した定義で作る。 */
  function saveSignalSheet(id: string) {
    guard(() => {
      const row = project.automations?.find((other) => other.id === id);
      if (!row || !isBatchRecord(row)) return;
      downloadBlob(
        new Blob([batchSignalSheet(row, hubTags)], {
          type: "text/markdown;charset=utf-8",
        }),
        batchSignalSheetFileName(row.name),
      );
    });
  }
  function duplicate(automationId: string) {
    guard(() => {
      const id = newId();
      if (oncommand({ type: "duplicate-automation", automationId, id }))
        selectedId = id;
    });
  }
  function remove(automationId: string) {
    guard(() => {
      // 次に選ぶ行は削除の前の一覧から決める（直後の props はまだ更新前のことがある）。
      const at = automations.findIndex((row) => row.id === automationId);
      const rest = automations.filter((row) => row.id !== automationId);
      const next = rest[Math.min(at, rest.length - 1)]?.id ?? null;
      if (oncommand({ type: "remove-automation", automationId }))
        selectedId = next;
    });
  }
  function toggle(event: Event, id: string) {
    const input = event.currentTarget as HTMLInputElement;
    const enabled = input.checked;
    // 結果は Project から描き直す。適用されなければ元の表示へ戻す。
    input.checked = !enabled;
    guard(() => {
      const automation = project.automations?.find((row) => row.id === id);
      if (automation)
        oncommand({
          type: "update-automation",
          automation: { ...automation, enabled },
        });
    });
  }
  function choose(id: string) {
    if (id !== selectedId)
      guard(() => {
        selectedId = id;
        addColumn = "";
        addTag = "";
      });
  }
  let valuesArea = $state<HTMLTextAreaElement>();
  let addColumn = $state("");
  let addTag = $state("");
  /** 「記録する値」の末尾へ 1 行足す。欄への入力と同じく、変更の適用で確定する。 */
  function addValue() {
    if (!valuesArea || !addColumn.trim() || !addTag.trim()) return;
    valuesArea.value = appendBatchValue(valuesArea.value, {
      column: addColumn.trim(),
      tag: addTag,
    });
    valuesArea.dispatchEvent(new Event("input", { bubbles: true }));
    valuesArea.scrollTop = valuesArea.scrollHeight;
    addColumn = "";
    addTag = "";
  }
  function addKey(event: KeyboardEvent) {
    if (event.key !== "Enter") return;
    // Enter でフォームごと適用しない。
    event.preventDefault();
    if (!event.isComposing && event.keyCode !== 229) addValue();
  }
  // IME の変換中は、確定の Enter や submit で適用しない。
  let composing = false;
  function composingKey(event: KeyboardEvent) {
    if (
      event.key === "Enter" &&
      (event.isComposing || event.keyCode === 229 || composing)
    )
      event.preventDefault();
  }
  function submit(event: SubmitEvent) {
    if (composing) {
      event.preventDefault();
      return;
    }
    onsubmit(event);
  }
</script>

<div class="automation-settings">
  <div class="list">
    <p class="hint">
      PLC の合図や時刻に応じて、画面を閉じていても server がタグへ書き込むか、DB
      に記録します。編集と保存だけでは動かず、「server へ適用」で動き始めます。
    </p>
    <div class="actions" role="group" aria-label="自動の処理の追加">
      <button disabled={disabled || full} onclick={() => add(newAutomation)}
        >処理を追加</button
      >
      <button disabled={disabled || full} onclick={() => add(newBatchHandshake)}
        >バッチ記録（ハンドシェイク）を追加</button
      >
    </div>
    {#if automations.length}
      <div class="scroll">
        <table aria-label="自動の処理">
          <thead
            ><tr
              ><th scope="col">有効</th><th scope="col">名前</th><th scope="col"
                >合図</th
              ></tr
            ></thead
          >
          <tbody>
            {#each automations as row (row.id)}
              <tr
                data-automation-id={row.id}
                class:selected={row.id === selectedId}
                aria-selected={row.id === selectedId}
              >
                <td
                  ><input
                    type="checkbox"
                    aria-label={`${row.name} を有効にする`}
                    checked={row.enabled}
                    {disabled}
                    onchange={(event) => toggle(event, row.id)}
                  /></td
                >
                <th scope="row"
                  ><button
                    class="name"
                    aria-label={`${row.name} を選ぶ`}
                    aria-pressed={row.id === selectedId}
                    onclick={() => choose(row.id)}>{row.name}</button
                  ></th
                >
                <td
                  >{triggerText(row.trigger)}{row.handshake
                    ? "（完了を返す）"
                    : ""}{#each warnings.get(row.id) ?? [] as text (text)}<span
                      class="warning">{text}</span
                    >{/each}</td
                >
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <p class="hint">自動の処理はありません。</p>
    {/if}
  </div>
  <div class="detail">
    {#if selected}
      {@const row = selected}
      <div class="actions" role="group" aria-label="選んだ処理">
        <button disabled={disabled || full} onclick={() => duplicate(row.id)}
          >処理を複製</button
        >
        <button {disabled} onclick={() => remove(row.id)}>処理を削除</button>
        {#if isBatchRecord(row)}
          <button onclick={() => saveSignalSheet(row.id)}
            >PLC 向けの信号表を保存</button
          >
        {/if}
      </div>
      {#key `${generation}:${row.id}`}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions (フォーム内のIME確定をsubmitへ流さない) -->
        <form
          use:drafts.track={automationFormValues(row)}
          data-editor-form="automation"
          data-automation-id={row.id}
          aria-label="自動の処理の詳細"
          onsubmit={submit}
          onkeydown={composingKey}
          oncompositionstart={() => (composing = true)}
          oncompositionend={() => (composing = false)}
        >
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">名前</span><input
              class="banto-field-control"
              name="name"
              required
              maxlength="100"
              {disabled}
            /></label
          >

          <fieldset>
            <legend>合図</legend>
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label">いつ動かすか</span><select
                class="banto-field-control"
                name="trigger"
                aria-label="いつ動かすか"
                {disabled}
                ><option value="risingEdge">bit の立ち上がり（0 → 1）</option
                ><option value="fallingEdge">bit の立ち下がり（1 → 0）</option
                ><option value="valueChanged">値の変化</option><option
                  value="period">一定の周期</option
                ><option value="daily">毎日の時刻</option></select
              ></label
            >

            <div class="when-tag">
              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">合図のタグ</span><input
                  class="banto-field-control"
                  name="triggerTag"
                  list={listId}
                  data-explicit-apply
                  maxlength="1024"
                  spellcheck="false"
                  {disabled}
                /></label
              >

              <p class="hint">
                server が値を読む前に次の値へ変わった合図は、拾えません。PLC
                の合図は、Hub の収集周期より長く保ってください。
              </p>
            </div>
            <div class="when-period">
              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">周期（ms）</span><input
                  class="banto-field-control"
                  name="periodMs"
                  inputmode="numeric"
                  placeholder="100〜86400000"
                  {disabled}
                /></label
              >
            </div>
            <div class="when-daily">
              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">時刻（server の現地時刻）</span
                ><input
                  class="banto-field-control"
                  name="at"
                  type="time"
                  {disabled}
                /></label
              >
            </div>
          </fieldset>
          <fieldset class="when-rising">
            <legend>PLC への応答</legend>
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label">完了を PLC に返すか</span><select
                class="banto-field-control"
                name="handshake"
                aria-label="完了を PLC に返すか"
                {disabled}
                ><option value="no">返さない</option><option value="yes"
                  >返す（要求と完了のハンドシェイク）</option
                ></select
              ></label
            >

            <div class="when-handshake">
              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">完了（done）のタグ</span><input
                  class="banto-field-control"
                  name="done"
                  list={listId}
                  data-explicit-apply
                  maxlength="1024"
                  spellcheck="false"
                  {disabled}
                /></label
              >

              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">失敗（ng）のタグ</span><input
                  class="banto-field-control"
                  name="ng"
                  list={listId}
                  data-explicit-apply
                  maxlength="1024"
                  spellcheck="false"
                  placeholder="使わない"
                  {disabled}
                /></label
              >

              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label"
                  >失敗の番号（errorCode）のタグ</span
                ><input
                  class="banto-field-control"
                  name="errorCode"
                  list={listId}
                  data-explicit-apply
                  maxlength="1024"
                  spellcheck="false"
                  placeholder="使わない"
                  {disabled}
                /></label
              >

              <div class="when-batch">
                <label class="banto-field banto-field--stacked"
                  ><span class="banto-field-label"
                    >済んだ番号（doneId）のタグ</span
                  ><input
                    class="banto-field-control"
                    name="doneId"
                    list={listId}
                    data-explicit-apply
                    maxlength="1024"
                    spellcheck="false"
                    placeholder="使わない"
                    {disabled}
                  /></label
                >
                <p class="hint">
                  server が、控えたバッチの番号を書き、受理されてから done を 1
                  にします。PLC が次へ進むのは、done が 1、ng が 0（ng
                  を使うとき）、この番号が自分の番号と同じ、の全部がそろったときだけです。done
                  が 1
                  でも番号が違えば、古い応答なので待ちます。バッチの識別と同じ型で、16
                  bit か 32 bit の整数のタグにします。番号の 0 は使えません。
                </p>
              </div>

              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label"
                  >要求が落ちるのを待つ長さ（ms）</span
                ><input
                  class="banto-field-control"
                  name="requestOffTimeoutMs"
                  inputmode="numeric"
                  {disabled}
                /></label
              >

              <p class="hint">
                合図のタグが PLC の要求です。PLC は、応答（done か
                ng。済んだ番号を使うときは上の条件）を見るまで要求を立てたままにし、done
                と ng が両方 0 に戻るまで次の要求を立てないでください。
              </p>
            </div>
          </fieldset>
          <fieldset>
            <legend>処理</legend>
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label">すること</span><select
                class="banto-field-control"
                name="action"
                aria-label="すること"
                {disabled}
                ><option value="write">タグへ書き込む</option><option
                  value="batchRecord">バッチ記録（DB に 1 行残す）</option
                >{#if row.action.kind === "showScreen"}<option
                    value="showScreen">画面の切替</option
                  >{/if}</select
              ></label
            >
            <p class="hint when-screen">
              画面の切替は、この版の server
              では実行できません（合図が来ると、失敗として記録します）。
            </p>
            <div class="when-batch">
              <p class="hint">
                要求の合図を受けたら、server
                がタグを読み直して控え、完了を返します。DB
                へは、控えたものを後から Hub の DB Command で 1
                行ずつ記録します。合図は「bit
                の立ち上がり」、完了は「返す」にしてください。PLC
                は、値とバッチの識別を置いてから要求を立て、応答まで変えないでください。
              </p>
              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">DB Command の名前</span><input
                  class="banto-field-control"
                  name="command"
                  maxlength="63"
                  spellcheck="false"
                  autocomplete="off"
                  placeholder="batch_log"
                  {disabled}
                /></label
              >
              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">バッチの識別のタグ</span><input
                  class="banto-field-control"
                  name="batchId"
                  list={listId}
                  data-explicit-apply
                  maxlength="1024"
                  spellcheck="false"
                  {disabled}
                /></label
              >
              <p class="hint">
                番号か文字列のタグです。同じバッチの記録は 1
                回だけなので、番号は使い回さないでください。
              </p>
              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">記録する値</span><textarea
                  class="banto-field-control values"
                  name="batchValues"
                  data-explicit-apply
                  rows="8"
                  spellcheck="false"
                  wrap="off"
                  {disabled}
                  bind:this={valuesArea}></textarea></label
              >
              <p class="hint">
                1 行に「列の名前」と「タグ」を並べます（{MAX_BATCH_VALUES}
                行まで）。表計算の 2 列をそのまま貼れます。列の名前は DB Command の計測値の名前で、過不足なく書きます。
              </p>
              <div class="add-value" role="group" aria-label="記録する値の追加">
                <input
                  aria-label="足す列の名前"
                  placeholder="列の名前"
                  data-immediate
                  maxlength="63"
                  spellcheck="false"
                  autocomplete="off"
                  {disabled}
                  bind:value={addColumn}
                  onkeydown={addKey}
                />
                <input
                  aria-label="足すタグ"
                  placeholder="タグ"
                  list={listId}
                  data-immediate
                  maxlength="1024"
                  spellcheck="false"
                  {disabled}
                  bind:value={addTag}
                  onkeydown={addKey}
                />
                <button
                  type="button"
                  disabled={disabled || !addColumn.trim() || !addTag.trim()}
                  onclick={addValue}>1 行足す</button
                >
              </div>
            </div>
            <div class="when-write">
              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">書込先のタグ</span><input
                  class="banto-field-control"
                  name="target"
                  list={listId}
                  data-explicit-apply
                  maxlength="1024"
                  spellcheck="false"
                  {disabled}
                /></label
              >

              <label class="banto-field banto-field--stacked"
                ><span class="banto-field-label">書く値</span><select
                  class="banto-field-control"
                  name="valueKind"
                  aria-label="書く値"
                  {disabled}
                  ><option value="on">ON（1）</option><option value="off"
                    >OFF（0）</option
                  ><option value="number">数</option><option value="tag"
                    >別のタグの値</option
                  ></select
                ></label
              >

              <div class="when-number">
                <label class="banto-field banto-field--stacked"
                  ><span class="banto-field-label">書く数</span><input
                    class="banto-field-control"
                    name="constant"
                    inputmode="decimal"
                    {disabled}
                  /></label
                >
              </div>
              <div class="when-source">
                <label class="banto-field banto-field--stacked"
                  ><span class="banto-field-label">元のタグ</span><input
                    class="banto-field-control"
                    name="sourceTag"
                    list={listId}
                    data-explicit-apply
                    maxlength="1024"
                    spellcheck="false"
                    {disabled}
                  /></label
                >
              </div>
            </div>
          </fieldset>
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">1 分の上限（回）</span><input
              class="banto-field-control"
              name="perMinute"
              inputmode="numeric"
              placeholder="60"
              {disabled}
            /></label
          >

          <p class="hint">
            1 分の起動の回数が上限を超えると、この処理だけが止まります。再開は
            Runtime の「自動の処理」からします。
          </p>
          <button type="submit" {disabled}>処理の変更を適用</button>
        </form>
      {/key}
    {/if}
  </div>
  <datalist id={listId}
    >{#each tagNames as name (name)}<option value={name}
      ></option>{/each}</datalist
  >
</div>

<style>
  button {
    padding: 6px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  button:hover {
    border-color: var(--banto-primary);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .automation-settings,
  .list,
  .detail,
  form,
  fieldset,
  fieldset div {
    display: grid;
    gap: 8px;
    min-width: 0;
    align-content: start;
  }
  /* 選んだ合図・処理で使う欄だけを出す（select の今の選択だけで決める）。 */
  form:has([name="trigger"] option[value="period"]:checked) .when-tag,
  form:has([name="trigger"] option[value="daily"]:checked) .when-tag,
  form:not(:has([name="trigger"] option[value="period"]:checked)) .when-period,
  form:not(:has([name="trigger"] option[value="daily"]:checked)) .when-daily,
  form:not(:has([name="trigger"] option[value="risingEdge"]:checked))
    .when-rising,
  form:not(:has([name="handshake"] option[value="yes"]:checked))
    .when-handshake,
  form:not(:has([name="action"] option[value="write"]:checked)) .when-write,
  form:not(:has([name="action"] option[value="batchRecord"]:checked))
    .when-batch,
  form:not(:has([name="action"] option[value="showScreen"]:checked))
    .when-screen,
  form:not(:has([name="valueKind"] option[value="number"]:checked))
    .when-number,
  form:not(:has([name="valueKind"] option[value="tag"]:checked)) .when-source {
    display: none;
  }
  .values {
    font-family: Consolas, ui-monospace, monospace;
    font-size: 13px;
    tab-size: 24;
    resize: vertical;
  }
  .add-value input {
    min-width: 0;
    padding: 6px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font: inherit;
    font-size: 13px;
  }
  fieldset .add-value {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) auto;
  }
  fieldset {
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    padding: 4px 8px 8px;
    margin: 0;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .scroll {
    max-height: 240px;
    overflow: auto;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
  }
  th,
  td {
    padding: 4px 6px;
    text-align: left;
    border-bottom: 1px solid var(--banto-border);
    word-break: break-all;
  }
  thead th {
    white-space: nowrap;
  }
  tr.selected {
    background: var(--banto-primary-tint);
    outline: 2px solid var(--banto-primary);
    outline-offset: -2px;
  }
  .warning {
    display: block;
    border-left: 3px solid var(--banto-warning, #d97706);
    padding-left: 6px;
  }
  .name {
    all: unset;
    cursor: pointer;
    word-break: break-all;
  }
  .name:focus-visible {
    outline: 2px solid var(--banto-focus-ring);
  }
  .hint {
    color: var(--banto-text-muted);
    font-size: 12px;
    margin: 0;
  }
  @container (min-width: 720px) {
    .automation-settings {
      grid-template-columns: minmax(260px, 2fr) minmax(320px, 3fr);
      gap: 16px;
    }
    .scroll {
      max-height: 60vh;
    }
  }
</style>
