<script lang="ts">
  import type { EquipmentSlot } from "../equipment";
  import {
    SCALE_DECIMALS_MAX,
    SCALE_UNIT_MAX,
    defaultSlotScale,
    parseWriteNumber,
    slotScaleProblem,
  } from "../slot-write-edit";
  /**
   * Edits the display range (`scale`) of one number slot (#311 F1a): the
   * faceplate's bar range, unit and digits. It is independent of the range an
   * operator may write (`write.input`).
   */
  let {
    slot,
    onchange,
    onkeydown,
  }: {
    slot: EquipmentSlot;
    onchange: (patch: Partial<EquipmentSlot>) => void;
    onkeydown: (event: KeyboardEvent) => void;
  } = $props();
  const scale = $derived(slot.scale);
  const problem = $derived(slotScaleProblem(slot));
  /** What is typed in a number field while it has focus ("-" and "1." stay). */
  let typing = $state<{ field: string; text: string }>();
  function shown(field: string, value: unknown) {
    if (typing?.field === field) return typing.text;
    return typeof value === "number" && isFinite(value) ? String(value) : "";
  }
  function typed(field: string, text: string) {
    typing = { field, text };
    return parseWriteNumber(text);
  }
</script>

<div
  class="scale"
  role="group"
  aria-label={`${slot.name || "slot"}の表示の範囲`}
>
  <label class="check"
    ><input
      type="checkbox"
      checked={!!scale}
      onchange={(event) =>
        onchange({
          scale: event.currentTarget.checked ? defaultSlotScale() : undefined,
        })}
    />表示の範囲を定義する（フェースプレートの棒）</label
  >
  {#if scale}
    <div class="fields">
      {#each ["min", "max"] as const as key (key)}
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label"
            >表示の範囲 {key === "min" ? "下限" : "上限"}</span
          ><input
            class="banto-field-control"
            aria-label={`表示の範囲 ${key === "min" ? "下限" : "上限"}`}
            inputmode="decimal"
            value={shown(key, scale[key])}
            aria-invalid={!isFinite(scale[key]) || scale.min >= scale.max
              ? "true"
              : undefined}
            oninput={(event) =>
              onchange({
                scale: {
                  ...scale,
                  [key]: typed(key, event.currentTarget.value),
                },
              })}
            onblur={() => (typing = undefined)}
            {onkeydown}
          /></label
        >
      {/each}
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">単位</span><input
          class="banto-field-control"
          aria-label="単位"
          placeholder="（なし）"
          maxlength={SCALE_UNIT_MAX * 2}
          value={scale.unit ?? ""}
          oninput={(event) =>
            onchange({
              scale: {
                ...scale,
                unit: event.currentTarget.value || undefined,
              },
            })}
          {onkeydown}
        /></label
      >
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">小数桁</span><select
          class="banto-field-control"
          aria-label="小数桁"
          value={scale.decimals === undefined ? "" : String(scale.decimals)}
          onchange={(event) =>
            onchange({
              scale: {
                ...scale,
                decimals:
                  event.currentTarget.value === ""
                    ? undefined
                    : Number(event.currentTarget.value),
              },
            })}
          ><option value="">（指定しない）</option
          >{#each Array.from({ length: SCALE_DECIMALS_MAX + 1 }, (_, n) => n) as n (n)}<option
              value={String(n)}>{n}</option
            >{/each}</select
        ></label
      >
    </div>
  {/if}
  {#if problem}<small class="problem" role="alert">{problem}</small>{/if}
</div>

<style>
  .scale {
    grid-column: 1 / -1;
    display: grid;
    gap: 6px;
  }
  .check {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .check input {
    width: auto;
  }
  .fields {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 6px;
  }
  .problem {
    color: var(--banto-danger);
  }
  input[aria-invalid="true"] {
    border-color: var(--banto-danger);
  }
</style>
