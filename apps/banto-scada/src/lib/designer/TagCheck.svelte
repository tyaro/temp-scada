<script lang="ts">
  import { StatusBadge } from "@banto/ui";
  import {
    usageAccessibleLabel,
    usageKey,
    usageLabel,
    type BindingUsage,
  } from "../binding-references";
  import { sampleSelection, type CatalogSelection } from "../catalog-session";
  import { catalogIndex } from "../equipment-binding-table";
  import type { Project } from "../project";
  import { checkScreenTags } from "../tag-check";
  // 画面のタグと Hub のタグ一覧との照合（#536 T3）。ひな形は行ごとのページで確かめる。
  let {
    expanded,
    catalogSelection,
    onopen,
  }: {
    /** ひな形を行ごとのページに置き換えた Project。 */
    expanded: Project;
    catalogSelection: CatalogSelection;
    onopen: (usage: BindingUsage) => void;
  } = $props();
  /** 1 度に描く名前・使用箇所の数。残りは件数だけを示す。 */
  const NAMES_SHOWN = 100;
  const USAGES_SHOWN = 20;
  // サンプル候補には現場のタグが無いので、照合しない。
  const ready = $derived(
    catalogSelection !== sampleSelection &&
      catalogSelection.available &&
      catalogSelection.isCurrent(),
  );
  const result = $derived(
    ready
      ? checkScreenTags(expanded, catalogIndex(catalogSelection.catalog))
      : null,
  );
  const problems = $derived(
    result ? [...result.missing, ...result.incompatible] : [],
  );
</script>

<section aria-label="Hub のタグ一覧との照合">
  {#if !result}
    <p>
      Hub
      のタグ一覧を取得すると、画面のタグが一覧にあるかをここで照合します（機器の割付は機器の表で照合します）。
    </p>
  {:else}
    <p role="status" data-tag-check-summary>
      Hub のタグ一覧と照合: {result.names} 件中、{problems.length
        ? `一覧に無い ${result.missing.length} 件・型が合わない ${result.incompatible.length} 件`
        : "問題はありません"}
    </p>
    {#if problems.length}
      <ul>
        {#each problems.slice(0, NAMES_SHOWN) as problem (`${problem.match}:${problem.externalName}`)}
          <li data-tag-problem={problem.externalName}>
            <span class="name">{problem.externalName}</span>
            <StatusBadge
              variant="warning"
              label={problem.match === "missing"
                ? "一覧に無い"
                : "型が合わない・無効"}
            />
            <div class="usages">
              {#each problem.usages.slice(0, USAGES_SHOWN) as usage (`${usage.screenId}:${usageKey(usage)}`)}
                <button
                  type="button"
                  aria-label={`${usage.screenName} の ${usageAccessibleLabel(usage)} を開く`}
                  onclick={() => onopen(usage)}
                  >{usage.screenName} / {usageLabel(usage)}</button
                >
              {/each}
              {#if problem.usages.length > USAGES_SHOWN}
                <small>ほか {problem.usages.length - USAGES_SHOWN} か所</small>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
      {#if problems.length > NAMES_SHOWN}
        <p>ほか {problems.length - NAMES_SHOWN} 件</p>
      {/if}
    {/if}
  {/if}
</section>

<style>
  section {
    margin: 8px 0;
    font-size: 12px;
  }
  p {
    margin: 0;
    color: var(--banto-text-muted);
    line-height: 1.7;
  }
  ul {
    max-height: 40vh;
    margin: 6px 0;
    padding: 0;
    overflow: auto;
    list-style: none;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
  }
  li {
    padding: 8px;
  }
  li + li {
    border-top: 1px solid var(--banto-border);
  }
  .name {
    margin-right: 8px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .usages {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-top: 6px;
  }
  button {
    padding: 5px 7px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
    text-align: left;
    overflow-wrap: anywhere;
    cursor: pointer;
  }
  button:hover {
    border-color: var(--banto-primary);
  }
  button:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
</style>
