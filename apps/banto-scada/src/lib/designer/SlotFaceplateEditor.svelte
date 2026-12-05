<script lang="ts">
  import type { EquipmentSlot, SlotFaceplate } from "../equipment";
  import {
    FACEPLATE_SHOWS,
    FACEPLATE_SHOW_LABELS,
    FACEPLATE_TEXT_MAX,
    SLOT_DESCRIPTION_MAX,
    SLOT_LABEL_MAX,
    slotFaceplateProblem,
  } from "../slot-write-edit";
  /**
   * Edits a slot's display name, description and where the faceplate shows it
   * (#311 F3, instrument-faceplate §2). Rules across slots (one badge, the
   * marker's bar, 16 lamps) are checked when the type is saved.
   */
  let {
    slot,
    slots,
    onchange,
    onkeydown,
  }: {
    slot: EquipmentSlot;
    /** The type's slots being edited, for the marker's bar. */
    slots: readonly EquipmentSlot[];
    onchange: (patch: Partial<EquipmentSlot>) => void;
    onkeydown: (event: KeyboardEvent) => void;
  } = $props();
  const problem = $derived(slotFaceplateProblem(slot));
  const shows = $derived(FACEPLATE_SHOWS[slot.type]);
  // Names are edited freely and checked for repeats only on save, so keep one
  // option per name: the `{#each}` key must not repeat while a name does.
  const bars = $derived(
    slots
      .filter(
        (other) =>
          other !== slot &&
          other.type === "number" &&
          !!other.scale &&
          other.faceplate?.show !== "marker" &&
          other.faceplate?.show !== "hbar" &&
          other.name,
      )
      .filter(
        (other, index, list) =>
          list.findIndex((item) => item.name === other.name) === index,
      ),
  );
  const name = $derived(slot.name || "slot");
  function show(value: string) {
    if (!value) return onchange({ faceplate: undefined });
    const next = value as SlotFaceplate["show"];
    const previous = slot.faceplate;
    onchange({
      faceplate:
        next === "alarm" || next === "lamp"
          ? {
              show: next,
              text:
                previous && "text" in previous
                  ? previous.text
                  : slot.name.slice(0, FACEPLATE_TEXT_MAX),
            }
          : next === "marker"
            ? { show: next, on: bars[0]?.name ?? "" }
            : { show: next },
    });
  }
</script>

<div class="faceplate" role="group" aria-label={`${name}の小窓の表示`}>
  <label class="banto-field banto-field--stacked"
    ><span class="banto-field-label">表示名</span><input
      class="banto-field-control"
      aria-label="表示名"
      title="小窓・項目の表・トレンドの凡例で slot 名の代わりに出します（空欄なら slot 名）"
      placeholder={slot.name || "（slot 名）"}
      maxlength={SLOT_LABEL_MAX * 2}
      value={slot.label ?? ""}
      oninput={(event) =>
        onchange({ label: event.currentTarget.value || undefined })}
      {onkeydown}
    /></label
  >
  <label class="banto-field banto-field--stacked description"
    ><span class="banto-field-label">説明</span><input
      class="banto-field-control"
      aria-label="説明"
      title="チューニングの窓の項目の表の下に出します"
      placeholder="（なし）"
      maxlength={SLOT_DESCRIPTION_MAX * 2}
      value={slot.description ?? ""}
      oninput={(event) =>
        onchange({ description: event.currentTarget.value || undefined })}
      {onkeydown}
    /></label
  >
  <label class="banto-field banto-field--stacked"
    ><span class="banto-field-label">小窓での表示</span><select
      class="banto-field-control"
      aria-label="小窓での表示"
      value={slot.faceplate?.show ?? ""}
      onchange={(event) => show(event.currentTarget.value)}
      ><option value="">（行だけ）</option>{#each shows as value (value)}<option
          {value}>{FACEPLATE_SHOW_LABELS[value]}</option
        >{/each}</select
    ></label
  >
  {#if slot.faceplate && "text" in slot.faceplate}
    {@const faceplate = slot.faceplate}
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label">灯の文字</span><input
        class="banto-field-control"
        aria-label="灯の文字"
        maxlength={FACEPLATE_TEXT_MAX * 2}
        value={faceplate.text}
        oninput={(event) =>
          onchange({
            faceplate: { ...faceplate, text: event.currentTarget.value },
          })}
        {onkeydown}
      /></label
    >
  {/if}
  {#if slot.faceplate?.show === "marker"}
    {@const faceplate = slot.faceplate}
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label">印を描く棒</span><select
        class="banto-field-control"
        aria-label="印を描く棒"
        value={faceplate.on}
        onchange={(event) =>
          onchange({
            faceplate: { show: "marker", on: event.currentTarget.value },
          })}
        ><option value="" disabled>（選ぶ）</option
        >{#each bars as bar (bar.name)}<option value={bar.name}
            >{bar.label ?? bar.name}</option
          >{/each}{#if faceplate.on && !bars.some((bar) => bar.name === faceplate.on)}<option
            value={faceplate.on}>{faceplate.on}（縦の棒にならない）</option
          >{/if}</select
      ></label
    >
  {/if}
  {#if problem}<small class="problem" role="alert">{problem}</small>{/if}
</div>

<style>
  .faceplate {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 6px;
  }
  .description {
    grid-column: span 2;
  }
  .problem {
    grid-column: 1 / -1;
    color: var(--banto-danger);
  }
</style>
