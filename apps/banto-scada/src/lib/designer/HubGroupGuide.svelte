<script lang="ts">
  import {
    HUB_GROUP_COLUMNS,
    HUB_GROUP_STEPS,
    hubGroupCells,
    hubGroupText,
    type HubTagCsvGroup,
  } from "../hub-tag-csv";
  /** What the last exported CSV cannot say: each group's write permission. */
  let { groups, fileName }: { groups: HubTagCsvGroup[]; fileName: string } =
    $props();
  let message = $state("");
  let error = $state("");
  async function copy() {
    message = "";
    error = "";
    try {
      await navigator.clipboard.writeText(hubGroupText(fileName, groups));
      message = "手順と表をコピーしました。CSV と一緒に渡してください。";
    } catch {
      error = "コピーできませんでした。手順と表を選んでコピーしてください。";
    }
  }
</script>

<section class="groups" aria-label="Hub のグループの確認">
  <p class="warn">取り込む前に、Hub でグループを確かめてください。</p>
  <ul>
    {#each HUB_GROUP_STEPS as step (step)}<li>{step}</li>{/each}
  </ul>
  <div class="scroll">
    <table aria-label="グループの書込みの許可">
      <thead
        ><tr
          >{#each HUB_GROUP_COLUMNS as column (column)}<th scope="col"
              >{column}</th
            >{/each}</tr
        ></thead
      >
      <tbody>
        {#each groups as row (`${row.connection}.${row.group}`)}
          <tr
            >{#each hubGroupCells(row) as cell, i (i)}<td>{cell}</td>{/each}</tr
          >
        {/each}
      </tbody>
    </table>
  </div>
  <div class="actions">
    <button type="button" onclick={copy}>手順と表をコピー</button>
    {#if message}<span aria-live="polite">{message}</span>{/if}
    {#if error}<span role="alert" class="error">{error}</span>{/if}
  </div>
</section>

<style>
  .groups {
    margin-bottom: 8px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    padding: 8px 12px;
    font-size: 12px;
  }
  p,
  ul {
    margin: 0 0 8px;
  }
  ul {
    padding-left: 18px;
  }
  .scroll {
    overflow: auto;
    max-height: 20vh;
  }
  table {
    border-collapse: collapse;
    width: 100%;
  }
  th,
  td {
    border-bottom: 1px solid var(--banto-border);
    padding: 4px 6px;
    text-align: left;
    white-space: nowrap;
  }
  thead th {
    position: sticky;
    top: 0;
    background: var(--banto-surface);
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
  }
  button {
    font: inherit;
    color: var(--banto-text);
    background: var(--banto-surface);
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    padding: 6px 12px;
    cursor: pointer;
  }
  button:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
  .warn {
    color: var(--banto-warning);
  }
  .error {
    color: var(--banto-danger);
  }
</style>
