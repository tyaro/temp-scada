<script lang="ts">
  import {
    ALARM_ACK_MODES,
    ALARM_LIMIT_KEYS,
    ALARM_SEVERITIES,
    MAX_ALARM_DEFINITIONS,
    newAlarmDefinition,
    type AlarmDefinition,
  } from "../alarms";
  import {
    activeLabelKeys,
    ALARM_CLASS_LABEL,
    alarmLabelValues,
    matchesAlarmLabels,
    type AlarmLabelFilter,
  } from "../alarm-labels";
  import AlarmCsv from "./AlarmCsv.svelte";
  import AlarmLabels from "./AlarmLabels.svelte";
  import { alarmDefinitionFormValues } from "./forms/alarm-definition-form";
  import { newId } from "../editor/model-helpers";
  import type { Project } from "../project";
  import type { EditCommand } from "../editor";
  import type { createDraftGuard } from "./drafts.svelte";

  /** 「プロジェクト設定」の「警報の設定」。一覧で追加・複製・削除・有効の切替、選んだ行を下の詳細で編集する。 */
  let {
    project,
    generation,
    drafts,
    disabled,
    tagNames = [],
    tags,
    problemRows = new Map(),
    oncommand,
    onsubmit,
  }: {
    project: Project;
    generation: number;
    drafts: ReturnType<typeof createDraftGuard>;
    disabled: boolean;
    /** 入力候補（タグ一覧の外部名）。 */
    tagNames?: readonly string[];
    /** 型を確かめるタグ一覧。無いときは型を確かめない。 */
    tags?: readonly { externalName: string; type: string }[];
    /** 警報サーバーが受け付けなかった保存済みの Project の行（0 始まり）と、その文（§4）。 */
    problemRows?: ReadonlyMap<string, readonly string[]>;
    oncommand: (command: EditCommand) => boolean;
    onsubmit: (event: SubmitEvent) => void;
  } = $props();

  const definitions = $derived(project.alarms?.definitions ?? []);
  let selectedId = $state<string | null>(null);
  const selected = $derived(
    definitions.find((row) => row.id === selectedId) ?? null,
  );
  const translationLocale = $derived(
    project.localization?.defaultLocale === "en" ? "ja" : "en",
  );
  const translationLanguage = $derived(
    translationLocale === "ja" ? "日本語" : "英語",
  );
  /** 選んだ警報と同じ訳の名前を持つ、ほかの警報。原文の名前と違って重複は許すので、知らせるだけ。 */
  const sameTranslation = $derived.by(() => {
    const name = selected?.nameTranslations?.[translationLocale];
    return name
      ? definitions.filter(
          (row) =>
            row.id !== selectedId &&
            row.nameTranslations?.[translationLocale] === name,
        )
      : [];
  });
  const full = $derived(definitions.length >= MAX_ALARM_DEFINITIONS);
  const listId = `alarm-tags-${Math.random().toString(36).slice(2)}`;

  /** 未適用の入力があれば先に確定してから行う（drafts.allow は確定待ちのとき後で呼ぶ）。 */
  function guard(action: () => unknown) {
    if (drafts.allow(action)) action();
  }
  function current(id: string) {
    return project.alarms?.definitions.find((row) => row.id === id);
  }
  function add(kind: "threshold" | "bit") {
    guard(() => {
      const id = newId();
      const definition = newAlarmDefinition(project, kind, id);
      if (oncommand({ type: "add-alarm-definition", definition })) {
        selectedId = id;
        // 足した警報は種別も区分も無いので、絞ったままだと一覧に出ない。
        chosenFilter = {};
      }
    });
  }
  function duplicate(id: string) {
    guard(() => {
      const copyId = newId();
      if (
        oncommand({
          type: "duplicate-alarm-definition",
          definitionId: id,
          id: copyId,
        })
      )
        selectedId = copyId;
    });
  }
  function remove(id: string) {
    guard(() => {
      // 次に選ぶ行は削除の前の一覧から決める（直後の props はまだ更新前のことがある）。
      const at = shownDefinitions.findIndex((row) => row.id === id);
      const rest = shownDefinitions.filter((row) => row.id !== id);
      const next = rest[Math.min(Math.max(at, 0), rest.length - 1)]?.id ?? null;
      if (!oncommand({ type: "remove-alarm-definition", definitionId: id }))
        return;
      selectedId = next;
    });
  }
  function toggle(event: Event, id: string) {
    const input = event.currentTarget as HTMLInputElement;
    const enabled = input.checked;
    // 結果は Project から描き直す。適用されなければ元の表示へ戻す。
    input.checked = !enabled;
    guard(() => {
      const definition = current(id);
      if (definition)
        oncommand({
          type: "update-alarm-definition",
          definition: { ...definition, enabled },
        });
    });
  }
  function choose(id: string) {
    if (id !== selectedId) guard(() => (selectedId = id));
  }
  // IME の変換中は、確定の Enter や submit で定義を適用しない（プロジェクト名のフォームと同じ保護）。
  let composing = false;
  function composingKey(event: KeyboardEvent) {
    if (
      event.key === "Enter" &&
      (event.isComposing || event.keyCode === 229 || composing)
    )
      event.preventDefault();
  }
  function submitDefinition(event: SubmitEvent) {
    if (composing) {
      event.preventDefault();
      return;
    }
    onsubmit(event);
  }
  const classes = $derived(
    (project.alarms?.classes ?? []).filter((row) => !row.retired),
  );
  const labelKeys = $derived(activeLabelKeys(project.alarms));
  /** ほかの警報で使っている、その区分の値。 */
  const labelValues = (key: string) => alarmLabelValues(definitions, key);
  /** 一覧の絞り込みの選択肢。先頭は種別。 */
  const filters = $derived([
    ...(classes.length
      ? [
          {
            key: ALARM_CLASS_LABEL,
            name: "種別",
            options: classes.map(({ key, name }) => [key, name]),
          },
        ]
      : []),
    ...labelKeys.map(({ key, name }) => ({
      key,
      name,
      options: labelValues(key).map((value) => [value, value]),
    })),
  ]);
  let chosenFilter = $state.raw<AlarmLabelFilter>({});
  /** 無くなった項目と値の絞り込みは効かせない。 */
  const filter = $derived(
    Object.fromEntries(
      filters.flatMap(({ key, options }) => {
        const value = chosenFilter[key];
        return value === null || options.some(([option]) => option === value)
          ? [[key, value]]
          : [];
      }),
    ) as AlarmLabelFilter,
  );
  /** 警報サーバーが受け付けなかった行は、絞り込んでいても見せる。 */
  const shownDefinitions = $derived(
    definitions.filter(
      (row) => problemRows.has(row.id) || matchesAlarmLabels(row, filter),
    ),
  );
  function chooseFilter(key: string, value: string) {
    const { [key]: _, ...rest } = chosenFilter;
    chosenFilter =
      value === ""
        ? rest
        : { ...rest, [key]: value === "-" ? null : value.slice(1) };
  }
  /** 種別を選んだとき、その種別の標準を欄に入れる。警報ごとに変えてよい。 */
  function chooseClass(
    event: Event & { currentTarget: HTMLSelectElement },
    kind: AlarmDefinition["source"]["kind"],
  ) {
    const { form, value } = event.currentTarget;
    const chosen = classes.find((row) => row.key === value);
    if (!form || !chosen) return;
    const set = (name: string, text: string) =>
      ((form.elements.namedItem(name) as HTMLSelectElement).value = text);
    if (kind === "bit") set("severity", chosen.severity);
    const auto = chosen.ackMode === "autoOnReturn";
    set("ackMode", auto ? "manual" : chosen.ackMode);
    set("autoReturn", auto ? "yes" : "no");
    // 欄を直接変えたので、未適用の入力を数え直させる。
    form.dispatchEvent(new Event("input"));
  }
  const kindLabel = (row: AlarmDefinition) =>
    row.source.kind === "bit" ? "bit" : "しきい値";
</script>

<div class="alarm-settings">
  <!-- 作業画面の幅が足りれば、左に定義の表、右に選んだ定義の詳細を置く（§2.2）。 -->
  <div class="list">
    <label class="blink"
      ><input
        type="checkbox"
        checked={project.alarms?.blinkUnacked ?? false}
        {disabled}
        onchange={(event) => {
          const input = event.currentTarget;
          const blinkUnacked = input.checked;
          input.checked = !blinkUnacked;
          guard(() => oncommand({ type: "set-alarm-blink", blinkUnacked }));
        }}
      />未確認の警報を点滅する</label
    >
    <div class="actions" role="group" aria-label="警報の定義の追加">
      <button disabled={disabled || full} onclick={() => add("threshold")}
        >しきい値の警報を追加</button
      >
      <button disabled={disabled || full} onclick={() => add("bit")}
        >bit の警報を追加</button
      >
    </div>
    <AlarmLabels
      {project}
      {generation}
      {drafts}
      {disabled}
      settled={guard}
      {oncommand}
      {onsubmit}
    />
    <AlarmCsv {project} {disabled} {tags} settled={guard} edit={oncommand} />
    {#if definitions.length && filters.length}
      <div class="actions" role="group" aria-label="警報の定義の絞り込み">
        {#each filters as { key, name, options } (key)}
          {@const value = filter[key]}
          <label
            >{name}
            <select
              aria-label={`${name}で絞る`}
              value={value === undefined
                ? ""
                : value === null
                  ? "-"
                  : `=${value}`}
              onchange={(event) => chooseFilter(key, event.currentTarget.value)}
              ><option value="">すべて</option
              >{#each options as [option, text] (option)}<option
                  value={`=${option}`}>{text}</option
                >{/each}<option value="-">（なし）</option></select
            ></label
          >
        {/each}
        <span class="hint" data-alarm-filter-count
          >{shownDefinitions.length} / {definitions.length} 件</span
        >
      </div>
    {/if}
    {#if definitions.length}
      <div class="scroll">
        <table aria-label="警報の定義">
          <thead
            ><tr
              ><th scope="col">有効</th><th scope="col">名前</th><th scope="col"
                >種類</th
              ></tr
            ></thead
          >
          <tbody>
            {#each shownDefinitions as row (row.id)}
              {@const problems = problemRows.get(row.id)}
              <tr
                data-alarm-id={row.id}
                data-alarm-problem={problems ? "" : undefined}
                title={problems?.join("\n")}
                class:problem={!!problems}
                class:selected={row.id === selectedId}
                aria-selected={row.id === selectedId}
              >
                <td
                  ><input
                    type="checkbox"
                    aria-label={`${row.name} を有効にする`}
                    checked={row.enabled}
                    {disabled}
                    onchange={(event) => toggle(event, row.id)}
                  /></td
                >
                <th scope="row"
                  ><button
                    class="name"
                    aria-label={`${row.name} を選ぶ`}
                    aria-pressed={row.id === selectedId}
                    onclick={() => choose(row.id)}>{row.name}</button
                  ></th
                >
                <td
                  >{kindLabel(row)}{#if problems}<span class="problem-mark"
                      >警報サーバーが受け付けません: {problems.join("、")}</span
                    >{/if}</td
                >
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <p class="hint">警報の定義はありません。</p>
    {/if}
  </div>
  <div class="detail">
    {#if selected}
      {@const row = selected}
      <div class="actions" role="group" aria-label="選んだ警報の定義">
        <button disabled={disabled || full} onclick={() => duplicate(row.id)}
          >警報を複製</button
        >
        <button {disabled} onclick={() => remove(row.id)}>警報を削除</button>
      </div>
      {#key `${generation}:${row.id}`}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions (フォーム内のIME確定をsubmitへ流さない) -->
        <form
          use:drafts.track={alarmDefinitionFormValues(
            row,
            labelKeys.map(({ key }) => key),
          )}
          data-editor-form="alarm-definition"
          data-alarm-id={row.id}
          aria-label="警報の定義の詳細"
          onsubmit={submitDefinition}
          onkeydown={composingKey}
          oncompositionstart={() => (composing = true)}
          oncompositionend={() => (composing = false)}
        >
          <p class="hint">種類: {kindLabel(row)}</p>
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">名前</span><input
              class="banto-field-control"
              name="name"
              required
              maxlength="100"
              {disabled}
            /></label
          >
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label"
              >名前の訳（{translationLanguage}）</span
            ><input
              class="banto-field-control"
              name="translatedName"
              maxlength="100"
              {disabled}
            /></label
          >
          {#if sameTranslation.length}
            <p class="hint" data-alarm-same-translation>
              訳した名前が同じ警報があります: {sameTranslation
                .slice(0, 3)
                .map((row) => row.name)
                .join("、")}{sameTranslation.length > 3 ? " ほか" : ""}
            </p>
          {/if}
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">タグの外部名</span><input
              class="banto-field-control"
              name="tag"
              required
              maxlength="1024"
              list={listId}
              data-explicit-apply
              {disabled}
            /></label
          >
          {#if classes.length}
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label">種別</span><select
                class="banto-field-control"
                name="labels.class"
                aria-label="種別"
                {disabled}
                onchange={(event) => chooseClass(event, row.source.kind)}
                ><option value="">なし</option
                >{#each classes as item (item.key)}<option value={item.key}
                    >{item.name}</option
                  >{/each}</select
              ></label
            >
            <p class="hint">
              種別を選ぶと、{row.source.kind === "bit" ? "重要度と ACK" : "ACK"} にその種別の標準が入ります。
            </p>
          {/if}
          {#each labelKeys as item (item.key)}
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label">{item.name}（区分）</span><input
                class="banto-field-control"
                name={`labels.${item.key}`}
                maxlength="64"
                list={`${listId}-${item.key}`}
                {disabled}
              /></label
            >
            <datalist id={`${listId}-${item.key}`}
              >{#each labelValues(item.key) as value (value)}<option {value}
                ></option>{/each}</datalist
            >
          {/each}
          {#if row.source.kind === "threshold"}
            {#each ALARM_LIMIT_KEYS as key (key)}
              {@const label = key.toUpperCase()}
              <fieldset class="limit">
                <legend>{label}</legend>
                <label class="banto-field banto-field--stacked"
                  ><span class="banto-field-label">{label} の値</span><input
                    class="banto-field-control"
                    name={`${key}.value`}
                    inputmode="decimal"
                    placeholder="使わない"
                    {disabled}
                  /></label
                >
                <label class="banto-field banto-field--stacked"
                  ><span class="banto-field-label">{label} の重要度</span
                  ><select
                    class="banto-field-control"
                    name={`${key}.severity`}
                    aria-label={`${label} の重要度`}
                    {disabled}
                    >{#each ALARM_SEVERITIES as [value, text] (value)}<option
                        {value}>{text}</option
                      >{/each}</select
                  ></label
                >
                <label class="banto-field banto-field--stacked"
                  ><span class="banto-field-label">{label} のメッセージ</span
                  ><input
                    class="banto-field-control"
                    name={`${key}.message`}
                    maxlength="200"
                    {disabled}
                  /></label
                >
                <label class="banto-field banto-field--stacked"
                  ><span class="banto-field-label"
                    >{label} のメッセージの訳（{translationLanguage}）</span
                  ><input
                    class="banto-field-control"
                    name={`${key}.translatedMessage`}
                    maxlength="200"
                    {disabled}
                  /></label
                >
              </fieldset>
            {/each}
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label">deadband</span><input
                class="banto-field-control"
                name="deadband"
                inputmode="decimal"
                placeholder="なし"
                {disabled}
              /></label
            >
          {:else}
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label">発生の条件</span><select
                class="banto-field-control"
                name="activeWhen"
                aria-label="発生の条件"
                {disabled}
                ><option value="true">ON で発生</option><option value="false"
                  >OFF で発生</option
                ></select
              ></label
            >
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label">重要度</span><select
                class="banto-field-control"
                name="severity"
                aria-label="重要度"
                {disabled}
                >{#each ALARM_SEVERITIES as [value, text] (value)}<option
                    {value}>{text}</option
                  >{/each}</select
              ></label
            >
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label">メッセージ</span><input
                class="banto-field-control"
                name="message"
                maxlength="200"
                {disabled}
              /></label
            >
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label"
                >メッセージの訳（{translationLanguage}）</span
              ><input
                class="banto-field-control"
                name="translatedMessage"
                maxlength="200"
                {disabled}
              /></label
            >
          {/if}
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">発生の遅延（ms）</span><input
              class="banto-field-control"
              name="onDelayMs"
              inputmode="numeric"
              placeholder="0"
              {disabled}
            /></label
          >
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">復帰の遅延（ms）</span><input
              class="banto-field-control"
              name="offDelayMs"
              inputmode="numeric"
              placeholder="0"
              {disabled}
            /></label
          >
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">ACK の要否</span><select
              class="banto-field-control"
              name="ackMode"
              aria-label="ACK の要否"
              {disabled}
              >{#each ALARM_ACK_MODES as [value, text] (value)}<option {value}
                  >{text}</option
                >{/each}</select
            ></label
          >
          <div class="ack-options">
            <label class="banto-field banto-field--stacked">
              <span class="banto-field-label">ブザー停止で自動 ACK</span>
              <select
                class="banto-field-control"
                name="ackOnSilence"
                aria-label="ブザー停止で自動 ACK"
                {disabled}
              >
                <option value="no">しない（この端末だけ消音）</option>
                <option value="yes">する（他の端末にも確認を反映）</option>
              </select>
            </label>
            <label class="banto-field banto-field--stacked">
              <span class="banto-field-label">自動復旧</span>
              <select
                class="banto-field-control"
                name="autoReturn"
                aria-label="自動復旧"
                {disabled}
              >
                <option value="no">しない（復帰後も未確認なら残す）</option>
                <option value="yes">する（復帰時に一覧から消す）</option>
              </select>
            </label>
          </div>
          <p class="hint no-ack">
            ACK 不要の警報は復帰時に一覧から消えます。履歴は残ります。
          </p>
          <p class="hint">
            限界は HH ≥ H &gt; L ≥ LL。値を空にした限界は使いません。
          </p>
          <p class="hint">
            訳は Project
            に保存します。「警報サーバーへ適用」で適用すると、運転画面とブラウザの運転端末の、「現在」の一覧と帯に出ます。警報サーバーを使わない（暫定の）警報では、Project
            の保存か「警報を適用」で適用すると、運転画面に出ます。
          </p>
          <button type="submit" {disabled}>警報の定義を適用</button>
        </form>
      {/key}
    {/if}
  </div>
  <datalist id={listId}
    >{#each tagNames as name (name)}<option value={name}
      ></option>{/each}</datalist
  >
</div>

<style>
  .ack-options {
    display: grid;
    gap: 0.5rem;
    min-width: 0;
  }
  form:has([name="ackMode"] option[value="manual"]:checked) .no-ack,
  form:not(:has([name="ackMode"] option[value="manual"]:checked)) .ack-options {
    display: none;
  }
  .alarm-settings,
  .list,
  .detail {
    display: grid;
    gap: 8px;
    min-width: 0;
    align-content: start;
  }
  .blink {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .scroll {
    max-height: 240px;
    overflow: auto;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
  }
  th,
  td {
    padding: 4px 6px;
    text-align: left;
    border-bottom: 1px solid var(--banto-border);
  }
  tr.selected {
    background: var(--banto-primary-tint);
    outline: 2px solid var(--banto-primary);
    outline-offset: -2px;
  }
  tr.problem {
    background: var(--banto-danger-tint, #fee2e2);
  }
  .problem-mark {
    display: block;
    color: var(--banto-danger, #b91c1c);
  }
  .name {
    all: unset;
    cursor: pointer;
    word-break: break-all;
  }
  .name:focus-visible {
    outline: 2px solid var(--banto-focus-ring);
  }
  .limit {
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    padding: 4px 8px 8px;
    margin: 0;
  }
  .hint {
    color: var(--banto-text-muted);
    font-size: 12px;
    margin: 0;
  }
  /* 作業画面（container）の幅が 720px 以上なら2列にする。基本の `.scroll` より後に置き、高さの上限を上書きする。 */
  @container (min-width: 720px) {
    .alarm-settings {
      grid-template-columns: minmax(260px, 2fr) minmax(320px, 3fr);
      gap: 16px;
    }
    .scroll {
      max-height: 60vh;
    }
  }
</style>
