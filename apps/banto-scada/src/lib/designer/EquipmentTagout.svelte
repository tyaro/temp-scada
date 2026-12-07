<script lang="ts">
  import { Modal } from "@banto/ui";
  import {
    formatTagTime,
    normalizeTagReason,
    recheckTagChange,
    requestTagChange,
    tagSummary,
    MAX_TAG_REASON_CHARS,
    type Reread,
    type TagChangeOutcome,
    type EquipmentTag,
    type EquipmentTagView,
    type TagoutHost,
  } from "../tagout";

  /**
   * 機器の小窓の段 1 の左の札の欄と、掛ける・外す小窓（equipment-tagout §7・
   * §8、#315 T3b）。札は server（Editor は模擬）が持ち、ここは写しを見せて
   * 掛け外しを頼むだけ。書込みを止める判定は host が行う（§5）。
   */
  let {
    view,
    host,
    projectId,
    projectDigest,
    equipmentId,
    equipmentCode,
    equipmentName,
    locked,
    refresh,
  }: {
    view: EquipmentTagView;
    host: TagoutHost;
    projectId: string;
    projectDigest: string;
    equipmentId: string;
    equipmentCode: string;
    equipmentName: string;
    /**
     * 掛け外しを送れない理由（実 Hub の購読中の模擬、書込みの検査の前の
     * Runtime）。札のボタンは押せ、小窓に理由を出して送信だけを止める。
     */
    locked: string | null;
    /** 一覧を読み直す。知らせを受けられる一覧を読めたら `true`。 */
    refresh: Reread;
  } = $props();

  /** §7 の注記。掛ける・外す小窓の両方に出す。 */
  const SCOPE_NOTE =
    "この札は、すべての端末の SCADA からの操作を止めます。現場の盤からの操作は止まりません。現場の安全隔離・非常停止の代わりではなく、機器が止まっていることも示しません。";
  /** 模擬の札の注記。止めるのはこの画面の模擬の書込みだけ（#492 オーナー）。 */
  const SIMULATED_SCOPE_NOTE =
    "この模擬の札は、この画面の模擬の書込みだけを止めます。ほかの端末・実際の機器には効きません。実際の札も現場の盤からの操作は止めず、現場の安全隔離・非常停止の代わりではありません。";

  let dialog = $state<
    { kind: "place" } | { kind: "remove"; tag: EquipmentTag } | null
  >(null);
  let reason = $state("");
  let problem = $state<string | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  /** 応答を失った掛け外し。送信のボタンを出さず「状態を再確認」だけにする。 */
  let unknown = $state<Extract<TagChangeOutcome, { kind: "unknown" }> | null>(
    null,
  );
  let opener: HTMLButtonElement | null = null;

  function open(next: NonNullable<typeof dialog>, event: MouseEvent) {
    opener = event.currentTarget as HTMLButtonElement;
    reason = "";
    problem = null;
    error = null;
    unknown = null;
    dialog = next;
  }
  function close() {
    if (busy) return;
    dialog = null;
  }

  async function submit() {
    if (!dialog || busy || unknown || locked !== null) return;
    const normalized = normalizeTagReason(reason);
    if (!normalized.ok) {
      problem = normalized.problem;
      return;
    }
    if (dialog.kind === "place" && normalized.value === null) {
      problem = "理由を入れてください";
      return;
    }
    problem = null;
    error = null;
    busy = true;
    const current = dialog;
    const outcome = await requestTagChange(
      () =>
        current.kind === "place"
          ? host.place({
              projectId,
              projectDigest,
              equipmentId,
              reason: normalized.value ?? "",
            })
          : host.remove({
              projectId: current.tag.projectId,
              equipmentId: current.tag.equipmentId,
              tagId: current.tag.id,
              ...(normalized.value === null
                ? {}
                : { reason: normalized.value }),
            }),
      refresh,
    );
    busy = false;
    if (outcome.kind === "done") dialog = null;
    else if (outcome.kind === "refused") error = outcome.text;
    else unknown = outcome;
  }

  /** 応答を失った後は、送り直さずに読み直しだけを許す（#492 オーナー）。 */
  async function recheck() {
    if (busy) return;
    busy = true;
    unknown = await recheckTagChange(refresh);
    busy = false;
  }

  /**
   * 札を確かめられないときの読み直し（#492 Codex）。知らせの登録に失敗した
   * 写しは知らせでは戻らないので、ここから登録ごとやり直せるようにする。
   */
  let retrying = $state(false);
  async function retry() {
    retrying = true;
    try {
      await refresh();
    } finally {
      retrying = false;
    }
  }

  const tagLabel = (tag: EquipmentTag) =>
    `札: ${tag.placedBy}・${tag.reason.split(/\r?\n/, 1)[0]}`;
</script>

{#if view.kind === "clear"}
  <button
    type="button"
    class="tag-button"
    data-tagout-place
    aria-label="札を掛ける"
    title="札を掛ける"
    onclick={(event) => open({ kind: "place" }, event)}>札</button
  >
{:else if view.kind === "tagged"}
  <button
    type="button"
    class="tag-mark"
    data-tagout-tag={view.tag.id}
    data-tagout-checkable={view.checkable ? "true" : "false"}
    aria-label={tagLabel(view.tag)}
    title={tagSummary(view.tag)}
    onclick={(event) =>
      view.kind === "tagged" && open({ kind: "remove", tag: view.tag }, event)}
    ><svg class="tag-shape" viewBox="0 0 12 14" aria-hidden="true"
      ><path d="M2 1h8v12l-4-3-4 3z" /></svg
    ><span class="tag-text"
      >{view.tag.placedBy}・{view.tag.reason.split(/\r?\n/, 1)[0]}</span
    ></button
  >
{:else if view.kind === "unknown"}
  <span class="tag-unknown-row"
    ><span
      class="tag-unknown"
      data-tagout-unknown
      title={view.reason}
      role="status">札を確かめられません</span
    ><button
      type="button"
      class="tag-retry"
      data-tagout-retry
      title="札を読み直す"
      disabled={retrying}
      onclick={retry}>読み直す</button
    ></span
  >
{:else}
  <span class="tag-loading" data-tagout-loading title="札を確かめています"
    >札…</span
  >
{/if}

<Modal
  open={!!dialog}
  title={dialog?.kind === "remove" ? "札を外す" : "札を掛ける"}
  onclose={close}
  focusFallback={() => opener}
>
  {#if dialog}
    <form
      class="tag-dialog"
      data-tagout-dialog={dialog.kind}
      onsubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      {#if host.simulated}<p class="simulated" data-tagout-simulated>
          模擬: scada-server へは送らず、この画面の中だけで札を掛け外しします
        </p>{/if}
      <dl>
        <dt>機器</dt>
        <dd>{equipmentCode} · {equipmentName}</dd>
        {#if dialog.kind === "remove"}
          <dt>掛けた人</dt>
          <dd>{dialog.tag.placedBy}</dd>
          <dt>掛けた端末</dt>
          <dd>{dialog.tag.placedFrom.name}</dd>
          <dt>時刻</dt>
          <dd>{formatTagTime(dialog.tag.placedAtMs)}</dd>
          <dt>理由</dt>
          <dd class="reason">{dialog.tag.reason}</dd>
        {/if}
      </dl>
      <label>
        {dialog.kind === "place"
          ? "理由（必須）"
          : "外す理由（掛けた本人でなければ必須）"}
        <input
          type="text"
          bind:value={reason}
          maxlength={MAX_TAG_REASON_CHARS * 2}
          aria-invalid={problem ? "true" : undefined}
          data-tagout-reason
        />
      </label>
      {#if problem}<p class="problem" role="alert" data-tagout-problem>
          {problem}
        </p>{/if}
      <!-- 札が書込みを止めない段階では、すべての端末を止めるとは書かない（#492 オーナー）。 -->
      {#if !locked}<p class="note" data-tagout-note>
          {host.simulated ? SIMULATED_SCOPE_NOTE : SCOPE_NOTE}
        </p>{/if}
      {#if locked}<p class="locked" role="status" data-tagout-locked>
          {locked}
        </p>{/if}
      {#if error}<p class="error" role="alert" data-tagout-error>
          {error}
        </p>{/if}
      {#if unknown}<p
          class="error"
          role="alert"
          data-tagout-unknown-outcome
          data-tagout-confirmed={unknown.confirmed ? "true" : "false"}
        >
          {unknown.text}
        </p>{/if}
      <div class="actions">
        <button type="button" onclick={close} disabled={busy}
          >{unknown ? "閉じる" : "取消"}</button
        >{#if unknown}<button
            type="button"
            class="execute"
            data-tagout-recheck
            disabled={busy}
            onclick={recheck}>状態を再確認</button
          >{:else}<button
            type="submit"
            class="execute"
            disabled={busy || locked !== null}
            >{dialog.kind === "place" ? "掛ける" : "外す"}</button
          >{/if}
      </div>
    </form>
  {/if}
</Modal>

<style>
  .tag-button,
  .tag-mark {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    max-width: 100%;
    min-height: 18px;
    padding: 0 6px;
    border: 1px solid var(--banto-border-strong, var(--banto-border));
    border-radius: 2px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font-size: 11px;
    font-weight: 600;
    cursor: pointer;
  }
  .tag-mark {
    border-color: var(--banto-warning);
    background: var(--banto-warning-tint);
    color: var(--banto-warning-tint-text);
  }
  .tag-button:disabled,
  .tag-mark:disabled {
    cursor: not-allowed;
    opacity: 0.7;
  }
  .tag-shape {
    flex: none;
    width: 10px;
    height: 12px;
    fill: var(--banto-warning);
  }
  .tag-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tag-unknown-row {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .tag-retry {
    padding: 0 6px;
    border: 1px solid var(--banto-border-strong, var(--banto-border));
    border-radius: 2px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font-size: 11px;
    cursor: pointer;
  }
  .tag-unknown,
  .tag-loading {
    display: inline-block;
    padding: 0 4px;
    border: 1px dashed var(--banto-border-strong, var(--banto-border));
    border-radius: 2px;
    font-size: 11px;
    color: var(--banto-text-muted, var(--banto-text));
  }
  .tag-dialog {
    display: grid;
    gap: 8px;
    min-width: min(420px, 80vw);
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 2px 12px;
    margin: 0;
  }
  dt {
    color: var(--banto-text-muted, var(--banto-text));
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .reason {
    white-space: pre-wrap;
  }
  label {
    display: grid;
    gap: 2px;
  }
  p {
    margin: 0;
  }
  .note {
    font-size: 12px;
    color: var(--banto-text-muted, var(--banto-text));
  }
  .problem,
  .error {
    color: var(--banto-danger);
  }
  .locked {
    font-size: 12px;
    font-weight: 600;
  }
  .simulated {
    font-size: 12px;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
