<script lang="ts">
  import { onDestroy } from "svelte";
  import {
    readSections,
    sameCargo,
    type Conveyor,
    type SectionArrays,
    type SectionSelection,
  } from "./conveyor";
  import type { OperatorEvent } from "./operator-event";
  let {
    layout,
    arrays,
    projectId,
    screenId,
    width,
    height,
    notify,
  }: {
    layout: Conveyor;
    arrays: SectionArrays;
    projectId: string;
    screenId: string;
    width: number;
    height: number;
    notify?: (e: OperatorEvent) => void;
  } = $props();
  const rows = $derived(readSections(layout, arrays));
  let selected = $state.raw<SectionSelection | null>(null);
  function clear() {
    if (selected)
      notify?.({ type: "section-clear", projectId, screenId, ...selected });
    selected = null;
  }
  function select(row: (typeof rows)[number]) {
    clear();
    selected = {
      objectId: layout.id,
      section: row.section,
      acquisition: row.acquisition,
      cargo: row.cargo,
    };
    notify?.({ type: "section-select", projectId, screenId, ...selected });
  }
  $effect(() => {
    if (!selected) return;
    const current = rows[selected.section - 1]?.cargo ?? null;
    if ((selected.cargo || current) && !sameCargo(selected.cargo, current))
      clear();
  });
  onDestroy(clear);
</script>

<div class="conveyor" aria-label="搬送区画" role="group">
  <svg
    aria-hidden="true"
    viewBox={`0 0 ${width} ${height}`}
    preserveAspectRatio="none"
    ><polyline
      points={layout.points.map((p) => `${p.x},${p.y}`).join(" ")}
      fill="none"
      stroke="currentColor"
      stroke-width="2"
    /></svg
  >
  {#each rows as row (row.section)}
    <button
      type="button"
      data-section={row.section}
      data-status={row.status}
      aria-label={`区画 ${row.section} ${row.cargo?.number ?? (row.status === "empty" ? "空席" : "未確認")}`}
      aria-pressed={selected?.section === row.section}
      style:left={(row.point.x / width) * 100 + "%"}
      style:top={(row.point.y / height) * 100 + "%"}
      style:background-color={row.color}
      onclick={() => select(row)}
      >{row.cargo?.number ?? (row.status === "empty" ? "−" : "?")}</button
    >
  {/each}
</div>

<style>
  .conveyor {
    position: absolute;
    inset: 0;
    pointer-events: none;
    overflow: hidden;
  }
  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  button {
    position: absolute;
    transform: translate(-50%, -50%);
    pointer-events: auto;
    border: 1px solid currentColor;
    border-radius: 0.25em;
    color: white;
    font: inherit;
    line-height: 1;
    padding: 0.12em;
  }
  button:focus-visible,
  button[aria-pressed="true"] {
    outline: 2px solid white;
    z-index: 1;
  }
</style>
