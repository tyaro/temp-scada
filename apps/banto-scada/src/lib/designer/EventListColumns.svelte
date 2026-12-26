<script lang="ts">
  import type { AlarmTable } from "../alarms";
  import type { EditCommand } from "../editor";
  import { EVENT_LIST_SOURCES } from "../event-list";
  import type {
    EventListColumn,
    EventListShape,
    EventListSource,
  } from "../project";
  // 警報の一覧に出すもの・出す表・ACK・列。変えるたびに確定する。
  let {
    screenId,
    objectId,
    shape,
    tables,
    disabled,
    edit,
  }: {
    screenId: string;
    objectId: string;
    shape: EventListShape;
    /** Project の警報の表。 */
    tables: readonly AlarmTable[];
    disabled: boolean;
    edit: (command: EditCommand) => boolean;
  } = $props();
  const source = $derived(EVENT_LIST_SOURCES[shape.source]);
  const labels = $derived(new Map(source.columns));
  const chosen = $derived<readonly EventListColumn[]>(shape.columns);
  const candidates = $derived(
    source.columns.filter(([column]) => !chosen.includes(column)),
  );
  const requiredText = $derived(
    source.required.map((column) => labels.get(column)).join("と"),
  );
  const set = (eventListColumns: EventListColumn[]) =>
    edit({ type: "update", screenId, objectId, patch: { eventListColumns } });
  function move(index: number, step: -1 | 1) {
    const columns = [...chosen];
    [columns[index], columns[index + step]] = [
      columns[index + step],
      columns[index],
    ];
    set(columns);
  }
</script>

<label class="source"
  >出すもの<select
    aria-label="出すもの"
    data-immediate
    {disabled}
    value={shape.source}
    onchange={(event) => {
      const eventListSource = event.currentTarget.value as EventListSource;
      if (
        !edit({
          type: "update",
          screenId,
          objectId,
          patch: { eventListSource },
        })
      )
        event.currentTarget.value = shape.source;
    }}
    >{#each Object.entries(EVENT_LIST_SOURCES) as [value, { label }] (value)}<option
        {value}>{label}</option
      >{/each}</select
  ></label
>
{#if shape.source === "alarmCurrent"}
  {#if tables.length}
    <label class="source"
      >出す表<select
        aria-label="出す表"
        data-immediate
        {disabled}
        value={shape.table ?? ""}
        onchange={(event) => {
          const eventListTable = event.currentTarget.value || null;
          if (
            !edit({
              type: "update",
              screenId,
              objectId,
              patch: { eventListTable },
            })
          )
            event.currentTarget.value = shape.table ?? "";
        }}
        ><option value="">すべての警報</option
        >{#each tables as table (table.id)}<option value={table.id}
            >{table.name}</option
          >{/each}</select
      ></label
    >
  {/if}
  <label class="ack"
    ><input
      type="checkbox"
      data-immediate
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
{/if}
<div class="event-list-columns" role="group" aria-label="表の列">
  <h4>表の列</h4>
  <ol>
    {#each chosen as column, index (column)}
      {@const name = labels.get(column)}
      {@const required = source.required.includes(column)}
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
          disabled={disabled || index === chosen.length - 1}
          aria-label={`「${name}」を右の列へ`}
          onclick={() => move(index, 1)}>右へ</button
        >
        <button
          type="button"
          disabled={disabled || required}
          title={required ? `${requiredText}の列は外せません` : undefined}
          aria-label={`「${name}」の列を外す`}
          onclick={() => set(chosen.filter((other) => other !== column))}
          >外す</button
        >
      </li>
    {/each}
  </ol>
  <select
    aria-label="足す列"
    data-immediate
    disabled={disabled || !candidates.length}
    value=""
    onchange={(event) => {
      const value = event.currentTarget.value as EventListColumn | "";
      event.currentTarget.value = "";
      if (value) set([...chosen, value]);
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
  .source,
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
