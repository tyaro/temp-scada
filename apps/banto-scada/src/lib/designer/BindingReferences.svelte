<script lang="ts">
  import BindingReplacement from "./BindingReplacement.svelte";
  import TagCheck from "./TagCheck.svelte";
  import type { CatalogSelection } from "../catalog-session";
  import type { Project } from "../project";
  import type { EditCommand } from "../editor";
  import type { createDraftGuard } from "./drafts.svelte";
  import { StatusBadge } from "@banto/ui";
  import {
    searchReferences,
    usageAccessibleLabel,
    usageKey,
    usageLabel,
    type BindingReference,
    type BindingUsage,
  } from "../binding-references";
  let {
    project,
    scope,
    editable,
    drafts,
    onedit,
    references,
    expanded,
    catalogSelection,
    onopen,
    onopenpage,
  }: {
    project: Project;
    scope: string;
    editable: boolean;
    drafts: ReturnType<typeof createDraftGuard>;
    onedit: (
      command: EditCommand,
      form: HTMLFormElement,
      onerror: (message: string) => void,
    ) => boolean;
    references: BindingReference[];
    /** ひな形を行ごとのページに置き換えた Project（照合に使う）。 */
    expanded: Project;
    catalogSelection: CatalogSelection;
    onopen: (usage: BindingUsage) => void;
    /** 展開後のページの使用箇所を開く。 */
    onopenpage: (usage: BindingUsage) => void;
  } = $props();
  let replacing = $state<string | null>(null);
  function beginReplacement(from: string) {
    const start = () => {
      replacing = from;
    };
    if (drafts.allow(start)) start();
  }
  let search = $state("");
  const filtered = $derived(searchReferences(references, search));
</script>

<!-- #331 D5: 左のタブの 1 つ。表示・非表示は dock が受け持ち、隠しても中身（検索語と置換の途中）は保つ。 -->
{#if references.length}
  <div class="references">
    <section aria-label="Project のタグ参照">
      <p>
        Project 内の割り当てから算出した一覧です。Hub
        のタグ一覧ではありません。使用箇所から編集できます。
      </p>
      <TagCheck {expanded} {catalogSelection} onopen={onopenpage} />
      <div class="search">
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">タグ参照を検索</span><input
            class="banto-field-control"
            type="search"
            bind:value={search}
            placeholder="外部名・配置名・画面名・静的テキスト"
          /></label
        >
        {#if search}<button onclick={() => (search = "")}>検索をクリア</button
          >{/if}
      </div>
      {#if replacing !== null}
        {#key replacing}<BindingReplacement
            {project}
            from={replacing}
            {scope}
            {editable}
            {drafts}
            {onedit}
            oncancel={() => (replacing = null)}
          />{/key}
      {/if}
      <p role="status">{filtered.length} / {references.length} タグを表示</p>
      {#if filtered.length}
        <div class="scroll">
          <table>
            <thead
              ><tr
                ><th scope="col">外部名</th><th scope="col">使用箇所</th><th
                  scope="col">接続状態</th
                ></tr
              ></thead
            >
            <tbody>
              {#each filtered as reference (reference.externalName)}
                <tr data-tag-reference={reference.externalName}>
                  <th scope="row"
                    >{reference.externalName}
                    <button
                      class="replace"
                      disabled={!editable}
                      aria-label={`${reference.externalName} を一括置換`}
                      onclick={() => beginReplacement(reference.externalName)}
                      >一括置換</button
                    >
                  </th>
                  <td
                    ><div class="usages">
                      {#each reference.usages as usage (usageKey(usage))}
                        <button
                          aria-label={`${usage.screenName} の ${usageAccessibleLabel(usage)} を編集`}
                          title={usage.name}
                          onclick={() => onopen(usage)}
                          >{usage.screenName} / {usageLabel(
                            usage,
                          )}{usage.visible === false
                            ? "（非表示）"
                            : ""}</button
                        >
                      {/each}
                    </div></td
                  >
                  <td><StatusBadge variant="neutral" label="未接続" /></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {:else}<p>一致するタグ参照がありません。</p>{/if}
    </section>
  </div>
{:else}
  <p class="empty">この Project にはタグ参照がありません。</p>
{/if}

<style>
  .replace {
    display: block;
    margin-top: 6px;
  }
  section {
    padding: 2px 0 8px;
    min-width: 0;
  }
  p {
    color: var(--banto-text-muted);
    font-size: 12px;
    line-height: 1.7;
    margin: 8px 0;
  }
  .search {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: end;
  }
  label {
    display: grid;
    gap: 5px;
    font-size: 12px;
    color: var(--banto-text-muted);
    flex: 1 1 220px;
    min-width: 0;
  }
  input,
  button {
    font: inherit;
    font-size: 12px;
    color: var(--banto-text);
    background: var(--banto-bg);
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    padding: 7px;
  }
  input {
    width: 100%;
    min-width: 0;
  }
  button {
    cursor: pointer;
    text-align: left;
    overflow-wrap: anywhere;
  }
  button:hover {
    border-color: var(--banto-primary);
  }
  button:focus-visible,
  input:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
  /* 縦は左の区画がスクロールする。狭い幅では表だけを横にスクロールする。 */
  .scroll {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
    font-size: 12px;
  }
  th,
  td {
    padding: 8px;
    border-top: 1px solid var(--banto-border);
    text-align: left;
    vertical-align: top;
    overflow-wrap: anywhere;
  }
  thead th {
    color: var(--banto-text-muted);
    font-weight: normal;
  }
  th:first-child {
    width: 40%;
  }
  th:last-child {
    width: 90px;
  }
  .usages {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  /* #331 D5: 左のタブの幅では 3 列が窮屈なので、1 つのタグを「外部名・接続状態」の行と
     使用箇所の行に組み直す（列の見出しは読み上げ用に残す）。 */
  .references {
    container-type: inline-size;
  }
  @container (max-width: 480px) {
    table,
    tbody {
      display: block;
    }
    thead {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip-path: inset(50%);
      white-space: nowrap;
    }
    tbody tr {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      border-top: 1px solid var(--banto-border);
    }
    tbody th,
    tbody td {
      width: auto;
      border-top: none;
    }
    tbody td:last-child {
      grid-column: 2;
      grid-row: 1;
    }
    tbody td:has(.usages) {
      grid-column: 1 / -1;
      padding-top: 0;
    }
  }
  @media (max-width: 500px) {
    th,
    td {
      padding: 6px 4px;
    }
    th:last-child {
      width: 72px;
    }
  }
</style>
