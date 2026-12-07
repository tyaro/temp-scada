<script lang="ts">
  import { Modal } from "@banto/ui";
  import type { Project } from "../../lib/project";
  import TagChangeDialog from "../../lib/designer/TagChangeDialog.svelte";
  import {
    RUNTIME_TAGOUT_ENFORCED,
    RUNTIME_TAGOUT_LOCKED_TEXT,
    type Reread,
    type TagoutHost,
    type TagoutSnapshot,
  } from "../../lib/tagout";
  import {
    tagEntryBadge,
    tagListRows,
    tagoutUnknownReason,
    type TagRow,
  } from "../../lib/tagout-list";

  /**
   * 札の一覧の窓（equipment-tagout §7、#315 T4a）。上端の「札 n」から開く。
   * 写しは Runtime の上端の `createTagoutMirror` のもので、表示にだけ使う。
   * 行の「外す」から外す小窓（`TagChangeDialog`、T3b と同じ規則）へ進む。
   */
  let {
    open,
    host,
    snapshot,
    project,
    projectDigest,
    refresh,
    onclose,
    focusFallback,
  }: {
    open: boolean;
    host: TagoutHost;
    snapshot: TagoutSnapshot;
    project: Project;
    projectDigest: string;
    refresh: Reread;
    onclose: () => void;
    focusFallback?: () => HTMLElement | null | undefined;
  } = $props();

  /** 書込みの検査（T2）の前は掛け外しを送らない（#492 オーナー）。 */
  const locked = RUNTIME_TAGOUT_ENFORCED ? null : RUNTIME_TAGOUT_LOCKED_TEXT;

  const rows = $derived(
    snapshot.kind === "loaded"
      ? tagListRows(
          snapshot.list.tags,
          project.manifest.projectId,
          project.equipment ?? [],
        )
      : [],
  );
  const unknown = $derived(tagoutUnknownReason(snapshot));
  /**
   * 札なしと言えるのは、上端の件数と同じく札の状態が ready で知らせを受けて
   * いる一覧だけ（照合待ち・知らせの登録前の空の一覧では断定しない、#493 オーナー）。
   */
  const confirmed = $derived(tagEntryBadge(snapshot).known);

  let dialog = $state<TagChangeDialog>();
  function openRemove(row: TagRow, event: MouseEvent) {
    dialog?.open(
      {
        kind: "remove",
        tag: row.tag,
        equipment: { code: row.code, name: row.name },
      },
      event.currentTarget as HTMLElement,
    );
  }

  let retrying = $state(false);
  async function retry() {
    retrying = true;
    try {
      await refresh();
    } finally {
      retrying = false;
    }
  }
</script>

<Modal {open} title="札の一覧" width="1000px" {onclose} {focusFallback}>
  <div class="tag-list" data-tag-list>
    <!-- 札が書込みを止めない段階では、止めるとは書かない（#492 オーナー）。 -->
    <p class="note" data-tag-list-note>
      {#if RUNTIME_TAGOUT_ENFORCED}
        札は SCADA
        からの操作だけを止めます。現場の盤からの操作は止まりません。現場の安全隔離・非常停止の代わりではなく、機器が止まっていることも示しません。
      {:else}
        この段階の札は、SCADA
        からの書込みもまだ止めません（書込みの検査をつなぐまで）。つないだ後も札が止めるのは
        SCADA
        からの操作だけで、現場の盤からの操作は止まりません。現場の安全隔離・非常停止の代わりではありません。
      {/if}
    </p>
    {#if unknown !== null}
      <p class="unknown" role="alert" data-tag-list-unknown>
        札を確かめられません（{unknown}）。表示中の札が今の状態とは限りません。
        <button
          type="button"
          disabled={retrying}
          onclick={retry}
          data-tag-list-retry>読み直す</button
        >
      </p>
    {:else if snapshot.kind === "loading" || (snapshot.kind === "loaded" && (!snapshot.tracking || snapshot.rereading))}
      <p role="status" data-tag-list-loading>札を確かめています…</p>
    {/if}
    <div class="table-wrap">
      <table aria-label="札の一覧">
        <thead>
          <tr>
            <th scope="col">区分</th>
            <th scope="col">機器番号</th>
            <th scope="col">名称</th>
            <th scope="col">掛けた人</th>
            <th scope="col">掛けた端末</th>
            <th scope="col">時刻</th>
            <th scope="col">理由</th>
            <th scope="col"><span class="visually-hidden">操作</span></th>
          </tr>
        </thead>
        <tbody>
          {#each rows as row (row.tag.id)}
            <tr
              class:outside={row.kind !== "current"}
              data-tag-list-row={row.tag.id}
              data-tag-list-kind={row.kind}
            >
              <td data-tag-list-kind-text
                >{#if row.kindText}<strong>{row.kindText}</strong>{/if}</td
              >
              <td>{row.code}</td>
              <td>{row.name}</td>
              <td>{row.placedBy}</td>
              <td>{row.placedFrom}</td>
              <td>{row.time}</td>
              <td class="reason">{row.reason}</td>
              <td
                ><button
                  type="button"
                  onclick={(event) => openRemove(row, event)}
                  aria-label={`${row.code} の札を外す`}
                  data-tag-list-remove>外す…</button
                ></td
              >
            </tr>
          {:else}
            {#if confirmed}
              <tr data-tag-list-empty
                ><td colspan="8">掛かっている札はありません。</td></tr
              >
            {/if}
          {/each}
        </tbody>
      </table>
    </div>
  </div>
</Modal>

<TagChangeDialog
  bind:this={dialog}
  {host}
  projectId={project.manifest.projectId}
  {projectDigest}
  {locked}
  {refresh}
/>

<style>
  .tag-list {
    display: grid;
    gap: 0.75rem;
    color: var(--banto-text);
  }
  p {
    margin: 0;
  }
  .note {
    font-size: 0.85rem;
    color: var(--banto-text-muted, var(--banto-text));
  }
  .unknown {
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-danger);
    background: var(--banto-surface);
  }
  .table-wrap {
    max-height: 55vh;
    overflow: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.85rem;
  }
  th,
  td {
    border-bottom: 1px solid var(--banto-border);
    padding: 0.3rem 0.4rem;
    text-align: left;
    vertical-align: top;
  }
  thead th {
    position: sticky;
    top: 0;
    background: var(--banto-surface);
  }
  tr.outside td {
    background: var(--banto-warning-tint);
    color: var(--banto-warning-tint-text);
  }
  .reason {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
</style>
