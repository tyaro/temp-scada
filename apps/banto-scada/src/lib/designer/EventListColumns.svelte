<script lang="ts">
  import type { EditCommand } from "../editor";
  import {
    EVENT_LIST_COLUMNS,
    REQUIRED_EVENT_LIST_COLUMNS,
  } from "../event-list";
  import type { EventListColumn, EventListShape } from "../project";
  // 警報の一覧の ACK と列。変えるたびに確定する。
  let {
    screenId,
    objectId,
    shape,
    disabled,
    edit,
  }: {
    screenId: string;
    objectId: string;
    shape: EventListShape;
    disabled: boolean;
    edit: (command: EditCommand) => boolean;
  } = $props();
  const labels = new Map(EVENT_LIST_COLUMNS);
  const candidates = $derived(
    EVENT_LIST_COLUMNS.filter(([column]) => !shape.columns.includes(column)),
  );
  const set = (eventListColumns: EventListColumn[]) =>
    edit({ type: "update", screenId, objectId, patch: { eventListColumns } });
  function move(index: number, step: -1 | 1) {
    const columns = [...shape.columns];
    [columns[index], columns[index + step]] = [
      columns[index + step],
      columns[index],
    ];
    set(columns);
  }
</script>

<label class="ack"
  ><input
    type="checkbox"
    {disabled}
    checked={shape.ack === true}
    onchange={(event) => {
      const eventListAck = event.currentTarget.checked;
      if (
        !edit({ type: "update", screenId, objectId, patch: { eventListAck } })
      )
        event.currentTarget.checked = !eventListAck;
    }}
  />選んだ警報を ACK できるようにする</label
>
<div class="event-list-columns" role="group" aria-label="表の列">
  <h4>表の列</h4>
  <ol>
    {#each shape.columns as column, index (column)}
      {@const name = labels.get(column)}
      {@const required = REQUIRED_EVENT_LIST_COLUMNS.includes(column)}
      <li>
        <span>{name}</span>
        <button
          type="button"
          disabled={disabled || index === 0}
          aria-label={`「${name}」を左の列へ`}
          onclick={() => move(index, -1)}>左へ</button
        >
        <button
          type="button"
          disabled={disabled || index === shape.columns.length - 1}
          aria-label={`「${name}」を右の列へ`}
          onclick={() => move(index, 1)}>右へ</button
        >
        <button
          type="button"
          disabled={disabled || required}
          title={required ? "状態と名前の列は外せません" : undefined}
          aria-label={`「${name}」の列を外す`}
          onclick={() => set(shape.columns.filter((other) => other !== column))}
          >外す</button
        >
      </li>
    {/each}
  </ol>
  <select
    aria-label="足す列"
    disabled={disabled || !candidates.length}
    value=""
    onchange={(event) => {
      const value = event.currentTarget.value as EventListColumn | "";
      event.currentTarget.value = "";
      if (value) set([...shape.columns, value]);
    }}
  >
    <option value=""
      >{candidates.length ? "列を足す…" : "すべての列を出しています"}</option
    >
    {#each candidates as [column, name] (column)}<option value={column}
        >{name}</option
      >{/each}
  </select>
</div>

<style>
  .ack {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-bottom: 8px;
    font-size: 12px;
  }
  .event-list-columns {
    display: grid;
    gap: 6px;
    font-size: 12px;
  }
  h4 {
    margin: 0;
    font-size: 12px;
  }
  ol {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 2px 0;
  }
  li span {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  li button {
    flex: none;
    margin: 0;
    padding: 3px 7px;
  }
</style>
