<script lang="ts">
  import TagChangeDialog from "./TagChangeDialog.svelte";
  import {
    tagPlacedByText,
    tagSummary,
    type Reread,
    type EquipmentTag,
    type EquipmentTagView,
    type TagoutHost,
  } from "../tagout";

  /**
   * 機器の小窓の段 1 の左の札の欄（equipment-tagout §7・§8、#315 T3b）。札は
   * server（Editor は模擬）が持ち、ここは写しを見せて掛ける・外す小窓
   * （`TagChangeDialog`）を開くだけ。書込みを止める判定は host が行う（§5）。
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

  let dialog = $state<TagChangeDialog>();
  const equipment = $derived({ code: equipmentCode, name: equipmentName });

  function openPlace(event: MouseEvent) {
    dialog?.open(
      { kind: "place", equipmentId, equipment },
      event.currentTarget as HTMLElement,
    );
  }
  function openRemove(tag: EquipmentTag, event: MouseEvent) {
    dialog?.open(
      { kind: "remove", tag, equipment },
      event.currentTarget as HTMLElement,
    );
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
    `札: ${tagPlacedByText(tag)}・${tag.reason.split(/\r?\n/, 1)[0]}`;
</script>

{#if view.kind === "clear"}
  <button
    type="button"
    class="tag-button"
    data-tagout-place
    aria-label="札を掛ける"
    title="札を掛ける"
    onclick={openPlace}>札</button
  >
{:else if view.kind === "tagged"}
  <button
    type="button"
    class="tag-mark"
    data-tagout-tag={view.tag.id}
    data-tagout-checkable={view.checkable ? "true" : "false"}
    aria-label={tagLabel(view.tag)}
    title={tagSummary(view.tag)}
    onclick={(event) => view.kind === "tagged" && openRemove(view.tag, event)}
    ><svg class="tag-shape" viewBox="0 0 12 14" aria-hidden="true"
      ><path d="M2 1h8v12l-4-3-4 3z" /></svg
    ><span class="tag-text"
      >{tagPlacedByText(view.tag)}・{view.tag.reason.split(/\r?\n/, 1)[0]}</span
    ></button
  >
{:else if view.kind === "unknown"}
  <span class="tag-unknown-row"
    >{#if view.placeable}<!-- 照合待ちでも server は掛け外しを受ける（#505 オーナー、S9b-5 受入 段 32）。 --><button
        type="button"
        class="tag-button"
        data-tagout-place
        aria-label="札を掛ける"
        title="札を掛ける"
        onclick={openPlace}>札</button
      >{/if}<span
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

<TagChangeDialog
  bind:this={dialog}
  {host}
  {projectId}
  {projectDigest}
  {locked}
  {refresh}
  currentTags={() =>
    // 照合待ち（unknown）は `null` のまま。掛ける入口の可否（placeable）とは別で、
    // 消失した応答の再確認は、照合待ちの一覧では「外す要求がもう効かない」と
    // 断定せず、控えを残す。
    view.kind === "tagged" ? [view.tag] : view.kind === "clear" ? [] : null}
/>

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
</style>
