<script lang="ts">
  import * as m from "../paraglide/messages.js";
  import { ALARM_CLASS_LABEL } from "../alarm-labels";
  import type { AlarmLabelChoice, AlarmLabelField } from "../alarm-tables";
  import type { DisplayLocale } from "../localization.svelte";

  /**
   * 種別と区分の絞り込みの欄（#480 L4b、docs/design/runtime/alarm-labels.md §6.2）。
   * 今出ている警報では、ある値から選ぶ。`history` では、今は無い値でも探せるように、
   * 区分を文字で入れ、「使わない」項目も出す。
   */
  let {
    fields,
    choice,
    onchange,
    history = false,
    locale,
  }: {
    fields: readonly AlarmLabelField[];
    choice: AlarmLabelChoice;
    onchange: (choice: AlarmLabelChoice) => void;
    history?: boolean;
    locale: DisplayLocale;
  } = $props();
  const uid = $props.id();

  /** 選択肢の値。空は「すべて」、`-` は「なし」、値は `=` を付けて分ける。 */
  const optionOf = (value: string | null | undefined) =>
    value === undefined ? "" : value === null ? "-" : `=${value}`;
  function pick(key: string, option: string) {
    const next = { ...choice };
    if (!option) delete next[key];
    else next[key] = option === "-" ? null : option.slice(1);
    onchange(next);
  }
  const unused = (retired: boolean) =>
    retired ? m.alarm_label_retired({}, { locale }) : "";
  const shown = $derived(fields.filter((field) => history || !field.retired));
  const optionsOf = (field: AlarmLabelField) => {
    const values = field.values.filter((item) => history || !item.retired);
    const chosen = choice[field.key];
    // 選んだ後に候補から消えても、絞り込んだままなのが見えるようにする。
    return typeof chosen === "string" &&
      !values.some(({ value }) => value === chosen)
      ? [
          ...values,
          {
            value: chosen,
            name: chosen,
            lang: field.valueLang,
            retired: false,
          },
        ]
      : values;
  };
</script>

{#each shown as field, index (field.key)}
  {@const isClass = field.key === ALARM_CLASS_LABEL}
  <label class="banto-field banto-field--stacked" data-label-filter={field.key}
    ><span class="banto-field-label"
      >{#if field.name === null}{m.alarm_label_class(
          {},
          { locale },
        )}{:else}<span lang={field.lang}>{field.name}</span>{/if}{unused(
        field.retired,
      )}</span
    >{#if history && !isClass}<input
        class="banto-field-control"
        list={`${uid}-${index}`}
        maxlength="64"
        value={choice[field.key] ?? ""}
        oninput={(event) =>
          pick(
            field.key,
            event.currentTarget.value ? `=${event.currentTarget.value}` : "",
          )}
      /><datalist id={`${uid}-${index}`}
        >{#each field.values as { value } (value)}<option {value}
          ></option>{/each}</datalist
      >{:else}<select
        class="banto-field-control"
        value={optionOf(choice[field.key])}
        onchange={(event) => pick(field.key, event.currentTarget.value)}
        ><option value="">{m.alarm_list_all({}, { locale })}</option
        >{#each optionsOf(field) as item (item.value)}<option
            value={optionOf(item.value)}
            lang={item.lang}>{item.name}{unused(item.retired)}</option
          >{/each}<option value="-">{m.alarm_label_none({}, { locale })}</option
        ></select
      >{/if}</label
  >
{/each}
