<script lang="ts">
  import { tick } from "svelte";
  import type { EditCommand } from "../editor";
  import type { Project, Screen } from "../project";
  import { screenEquipmentIds, type ScreenTemplate } from "../screen-template";
  import type { createDraftGuard } from "./drafts.svelte";
  import { templateTranslationLocale } from "./forms/screen-template-form";
  import {
    equipmentNeeds,
    sameTypeEquipment,
    templateEquipmentColumns,
  } from "./template-equipment";
  import TemplateCsv from "./TemplateCsv.svelte";
  import TemplateEquipmentPicker from "./TemplateEquipmentPicker.svelte";

  // 画面のひな形の引数と、インスタンスの表（#536 T1c）。
  // 仕様: docs/design/editor/screen-template.md の「編集」。
  let {
    project,
    screen,
    template,
    drafts,
    disabled,
    edit,
    onsubmit,
  }: {
    project: Project;
    screen: Screen;
    template: ScreenTemplate;
    drafts: ReturnType<typeof createDraftGuard>;
    disabled: boolean;
    edit: (command: EditCommand) => boolean;
    onsubmit: (event: SubmitEvent) => void;
  } = $props();
  // 編集できない間（読込・置換の確認など）、値の欄は `disabled` でなく `readonly` に
  // する。`disabled` の欄はフォームの値から外れ、未適用の入力が確定のときに消える。
  const id = $props.id();
  let root = $state<HTMLDetailsElement>();
  let newName = $state("");
  let renaming = $state<string | null>(null);
  let renamed = $state("");
  const locale = $derived(templateTranslationLocale(project, template));
  const localeLabel = $derived(locale === "en" ? "英語" : "日本語");
  const names = $derived(template.parameters.map(({ name }) => name));
  const columns = $derived(templateEquipmentColumns(screen, template));
  const shared = $derived(template.sharedEquipment ?? []);
  const used = $derived(new Set(screenEquipmentIds(screen)));
  const addable = $derived(
    (project.equipment ?? []).filter(
      ({ id }) => !columns.includes(id) && !shared.includes(id),
    ),
  );
  // 確定値は drafts.track の update で届ける（ほかの行の未適用の入力を消さない）。
  const saved = $derived(
    Object.fromEntries(
      template.instances
        .flatMap((row) =>
          names.flatMap((name) => [
            [`value:${row.id}:${name}`, row.values[name] ?? ""],
            [
              `translation:${row.id}:${name}`,
              (locale && row.valueTranslations?.[locale]?.[name]) || "",
            ],
          ]),
        )
        .concat(
          template.instances.flatMap((row) =>
            columns.map((from) => [
              `equipment:${row.id}:${from}`,
              row.equipment?.[from] ?? "",
            ]),
          ),
        ),
    ),
  );
  /** 機器を選ぶ欄の用途。行を足す・行を写す・機器の列を足す（共通から替える）。 */
  let picking = $state<
    { kind: "row"; copyOf?: string } | { kind: "column"; from: string } | null
  >(null);
  let newEquipment = $state("");
  const equipmentLabel = (equipmentId: string) => {
    const item = project.equipment?.find(({ id }) => id === equipmentId);
    return item ? item.code : "（見つからない機器）";
  };
  const needs = $derived(equipmentNeeds(screen));
  /** 行を足す・写すときに選ぶ機器。写す行で隠した部品だけが使う機器は聞かない。 */
  const rowColumns = (copyOf?: string) => {
    const row = template.instances.find(({ id }) => id === copyOf);
    return columns.filter(needs(row));
  };
  /** 選ぶ欄に渡す表。隠した部品だけが使う機器の対応は、使用中と数えない。 */
  const pickTemplate = $derived({
    ...template,
    instances: template.instances.map((row) => {
      const needed = needs(row);
      return {
        ...row,
        equipment: Object.fromEntries(
          Object.entries(row.equipment ?? {}).filter(([from]) => needed(from)),
        ),
      };
    }),
  });
  const pickFields = $derived.by(() => {
    if (picking?.kind === "column") {
      const { from } = picking;
      return template.instances.flatMap((row, index) =>
        needs(row)(from)
          ? [{ key: row.id, label: `${index + 1} 行目`, from }]
          : [],
      );
    }
    return rowColumns(picking?.copyOf).map((from) => ({
      key: from,
      label: equipmentLabel(from),
      from,
    }));
  });
  const pickTitle = $derived.by(() => {
    if (picking?.kind === "column")
      return `機器「${equipmentLabel(picking.from)}」を行ごとに選ぶ`;
    const copyOf = picking?.copyOf;
    return copyOf
      ? `${template.instances.findIndex(({ id }) => id === copyOf) + 1} 行目を写した行の機器`
      : "足す行の機器";
  });
  /**
   * 未適用の入力を片付けてから行う。`edit` に任せると、片付けた後の適用の成否が
   * 戻らず、成功した後の後始末（欄を閉じるなど）ができない（#669 レビュー）。
   */
  function settled(run: () => void) {
    if (drafts.allow(run)) run();
  }
  function addRow(copyOf?: string) {
    if (rowColumns(copyOf).length) picking = { kind: "row", copyOf };
    else insertRow(copyOf, columns.length ? {} : undefined);
  }
  function insertRow(copyOf?: string, equipment?: Record<string, string>) {
    return edit(
      copyOf
        ? {
            type: "duplicate-template-row",
            screenId: screen.id,
            rowId: copyOf,
            equipment,
          }
        : { type: "add-template-row", screenId: screen.id, equipment },
    );
  }
  function setEquipment(
    equipmentId: string,
    targets: Record<string, string> | "shared" | null,
  ) {
    return edit({
      type: "set-template-equipment",
      screenId: screen.id,
      equipmentId,
      targets,
    });
  }
  function confirmPick(chosen: Record<string, string>) {
    const target = picking;
    if (!target) return;
    settled(() => {
      if (
        target.kind === "column"
          ? setEquipment(target.from, chosen)
          : insertRow(target.copyOf, chosen)
      ) {
        picking = null;
        newEquipment = "";
      }
    });
  }
  function addParameter() {
    const name = newName.trim();
    settled(() => {
      if (edit({ type: "add-template-parameter", screenId: screen.id, name }))
        newName = "";
    });
  }
  function startRename(name: string) {
    renaming = name;
    renamed = name;
    void tick().then(() =>
      root
        ?.querySelector<HTMLInputElement>("[data-parameter-rename]")
        ?.select(),
    );
  }
  function rename() {
    const name = renaming;
    if (disabled || name === null) return;
    settled(() => {
      if (
        edit({
          type: "rename-template-parameter",
          screenId: screen.id,
          name,
          newName: renamed.trim(),
        })
      )
        renaming = null;
    });
  }
  function enter(event: KeyboardEvent, run: () => void) {
    if (event.key !== "Enter" || event.isComposing || event.keyCode === 229)
      return;
    event.preventDefault();
    run();
  }
</script>

<details class="template-table" open bind:this={root}>
  <summary
    >ひな形の表<small
      >引数 {names.length} 件・{template.instances.length} ページ</small
    ></summary
  >
  <div class="parameters" role="group" aria-label="ひな形の引数">
    {#each names as name (name)}
      <span class="parameter">
        {#if renaming === name}
          <input
            data-parameter-rename
            class="banto-field-control"
            aria-label={`引数「${name}」の新しい名前`}
            maxlength="32"
            readonly={disabled}
            bind:value={renamed}
            onkeydown={(event) => {
              if (event.key === "Escape") renaming = null;
              else enter(event, rename);
            }}
          />
          <button type="button" {disabled} onclick={rename}>変更</button>
          <button type="button" onclick={() => (renaming = null)}>やめる</button
          >
        {:else}
          <code>{`{${name}}`}</code>
          <button
            type="button"
            {disabled}
            aria-label={`引数「${name}」の名前を変更`}
            onclick={() => startRename(name)}>名前変更</button
          >
          <button
            type="button"
            {disabled}
            aria-label={`引数「${name}」を削除`}
            onclick={() =>
              edit({
                type: "remove-template-parameter",
                screenId: screen.id,
                name,
              })}>削除</button
          >
        {/if}
      </span>
    {/each}
    <span class="parameter">
      <input
        class="banto-field-control"
        aria-label="追加する引数の名前"
        placeholder="例: prefix"
        maxlength="32"
        disabled={disabled || names.length >= 16}
        bind:value={newName}
        onkeydown={(event) => enter(event, addParameter)}
      />
      <button
        type="button"
        disabled={disabled || !newName.trim() || names.length >= 16}
        onclick={addParameter}>引数を追加</button
      >
    </span>
  </div>
  {#if project.equipment?.length}
    <div class="parameters" role="group" aria-label="ひな形の機器">
      {#each columns as from (from)}
        <span class="parameter" data-template-equipment={from}>
          <span>機器 {equipmentLabel(from)}（行ごと）</span>
          <button
            type="button"
            {disabled}
            aria-label={`機器「${equipmentLabel(from)}」を全ページで共通にする`}
            onclick={() => setEquipment(from, "shared")}>共通にする</button
          >
          {#if !used.has(from)}
            <button
              type="button"
              {disabled}
              aria-label={`機器「${equipmentLabel(from)}」の列を外す`}
              onclick={() => setEquipment(from, null)}>外す</button
            >
          {/if}
        </span>
      {/each}
      {#each shared as from (from)}
        <span class="parameter" data-template-equipment={from}>
          <span>機器 {equipmentLabel(from)}（全ページで共通）</span>
          <button
            type="button"
            {disabled}
            aria-label={`機器「${equipmentLabel(from)}」を行ごとに選ぶ`}
            onclick={() => (picking = { kind: "column", from })}
            >行ごとに選ぶ</button
          >
          {#if !used.has(from)}
            <button
              type="button"
              {disabled}
              aria-label={`共通の機器「${equipmentLabel(from)}」を外す`}
              onclick={() => setEquipment(from, null)}>外す</button
            >
          {/if}
        </span>
      {/each}
      <span class="parameter">
        <select
          class="banto-field-control"
          aria-label="ひな形で使う機器"
          disabled={disabled || !addable.length}
          bind:value={newEquipment}
        >
          <option value="">ひな形で使う機器…</option>
          {#each addable as item (item.id)}
            <option value={item.id}>{item.code} {item.name}</option>
          {/each}
        </select>
        <button
          type="button"
          disabled={disabled || !newEquipment || !template.instances.length}
          onclick={() => (picking = { kind: "column", from: newEquipment })}
          >行ごとに選ぶ</button
        >
        <button
          type="button"
          disabled={disabled || !newEquipment}
          onclick={() => {
            const equipmentId = newEquipment;
            settled(() => {
              if (setEquipment(equipmentId, "shared")) newEquipment = "";
            });
          }}>全ページで共通にする</button
        >
      </span>
    </div>
    <p>
      ひな形に機器の部品を置く前に、その機器をここで足します。行ごとに選んだ機器が、そのページの表示と操作の相手になります。
    </p>
  {/if}
  {#if picking}
    {#key picking}
      <TemplateEquipmentPicker
        {project}
        template={pickTemplate}
        title={pickTitle}
        fields={pickFields}
        confirm={picking.kind === "column"
          ? "この機器にする"
          : "この機器で行を追加"}
        {disabled}
        onconfirm={confirmPick}
        oncancel={() => (picking = null)}
      />
    {/key}
  {/if}
  <p id={`${id}-hint`}>
    タグ名・文言・画面名に {"{名前}"} と書くと、行ごとの値に置き換わります（文字としての
    {"{ }"} は {"{{ }}"}）。1 行が運転表示の 1 ページになります。
  </p>
  <form
    use:drafts.track={saved}
    data-editor-form="screen-template"
    aria-label="ひな形の表の値"
    aria-describedby={`${id}-hint`}
    {onsubmit}
  >
    <div class="scroll">
      <table aria-label="インスタンスの表">
        <thead>
          <tr>
            <th scope="col">行</th>
            {#each names as name (name)}
              <th scope="col">{name}</th>
              {#if locale}<th scope="col">{name}（{localeLabel}）</th>{/if}
            {/each}
            {#each columns as from (from)}
              <th scope="col">機器 {equipmentLabel(from)}</th>
            {/each}
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each template.instances as row, index (row.id)}
            <tr data-template-row={row.id}>
              <th scope="row"
                >{index + 1}{#if row.hiddenObjectIds}<small
                    >（{row.hiddenObjectIds.length} 個を隠す）</small
                  >{/if}</th
              >
              {#each names as name (name)}
                <td
                  ><input
                    class="banto-field-control"
                    name={`value:${row.id}:${name}`}
                    aria-label={`${index + 1} 行目の ${name}`}
                    maxlength="200"
                    readonly={disabled}
                  /></td
                >
                {#if locale}
                  <td
                    ><input
                      class="banto-field-control"
                      name={`translation:${row.id}:${name}`}
                      lang={locale}
                      aria-label={`${index + 1} 行目の ${name}（${localeLabel}）`}
                      placeholder="（訳なし）"
                      maxlength="200"
                      readonly={disabled}
                    /></td
                  >
                {/if}
              {/each}
              {#each columns as from (from)}
                <td
                  ><select
                    class="banto-field-control"
                    name={`equipment:${row.id}:${from}`}
                    data-explicit-apply
                    aria-label={`${index + 1} 行目の機器（${equipmentLabel(from)}）`}
                    aria-disabled={disabled}
                    inert={disabled}
                  >
                    <option value="">（なし）</option>
                    {#each sameTypeEquipment(project, from) as item (item.id)}
                      <option value={item.id}>{item.code} {item.name}</option>
                    {/each}
                  </select></td
                >
              {/each}
              <td class="row-actions">
                {#each [["up", "上へ", index === 0], ["down", "下へ", index === template.instances.length - 1]] as const as [direction, label, edge] (direction)}
                  <button
                    type="button"
                    aria-label={`${index + 1} 行目を${label}`}
                    disabled={disabled || edge}
                    onclick={() =>
                      edit({
                        type: "move-template-row",
                        screenId: screen.id,
                        rowId: row.id,
                        direction,
                      })}>{label}</button
                  >
                {/each}
                <button
                  type="button"
                  aria-label={`${index + 1} 行目を複製`}
                  disabled={disabled || template.instances.length >= 100}
                  onclick={() => addRow(row.id)}>複製</button
                >
                <button
                  type="button"
                  aria-label={`${index + 1} 行目を削除`}
                  {disabled}
                  onclick={() =>
                    edit({
                      type: "remove-template-row",
                      screenId: screen.id,
                      rowId: row.id,
                    })}>削除</button
                >
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <div class="actions">
      <button
        type="button"
        disabled={disabled || template.instances.length >= 100}
        onclick={() => addRow()}>行を追加</button
      >
      <button
        type="submit"
        disabled={disabled ||
          !(names.length + columns.length) ||
          !template.instances.length}>表の値を適用</button
      >
    </div>
  </form>
  <div class="actions">
    <TemplateCsv {project} {screen} {template} {disabled} {settled} {edit} />
  </div>
</details>

<style>
  .template-table {
    margin-top: 8px;
    padding: 6px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font-size: 12px;
  }
  summary {
    cursor: pointer;
    font-weight: 600;
  }
  summary small {
    margin-left: 10px;
    font-weight: normal;
    color: var(--banto-text-muted);
  }
  p {
    margin: 0 0 6px;
    color: var(--banto-text-muted);
  }
  .parameters,
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 14px;
    margin: 6px 0;
  }
  .parameter {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .parameter input {
    width: 130px;
  }
  button {
    padding: 4px 9px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font: inherit;
    white-space: nowrap;
    cursor: pointer;
  }
  button:hover:not(:disabled) {
    border-color: var(--banto-primary);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  input {
    box-sizing: border-box;
    padding: 3px 6px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
  }
  select {
    max-width: 220px;
    padding: 3px 6px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
  }
  select[inert] {
    opacity: 0.6;
  }
  input:read-only {
    opacity: 0.6;
  }
  .scroll {
    max-height: 22vh;
    overflow: auto;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
  }
  table {
    border-collapse: collapse;
    width: max-content;
    min-width: 100%;
  }
  th,
  td {
    padding: 3px 6px;
    border-bottom: 1px solid var(--banto-border);
    text-align: left;
    white-space: nowrap;
  }
  thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--banto-surface);
  }
  td input {
    width: 160px;
  }
</style>
