<script lang="ts">
  import { tick } from "svelte";
  import type { EditCommand } from "../editor";
  import type { Project, Screen } from "../project";
  import type { ScreenTemplate } from "../screen-template";
  import type { createDraftGuard } from "./drafts.svelte";
  import { templateTranslationLocale } from "./forms/screen-template-form";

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
  // 確定値は drafts.track の update で届ける（ほかの行の未適用の入力を消さない）。
  const saved = $derived(
    Object.fromEntries(
      template.instances.flatMap((row) =>
        names.flatMap((name) => [
          [`value:${row.id}:${name}`, row.values[name] ?? ""],
          [
            `translation:${row.id}:${name}`,
            (locale && row.valueTranslations?.[locale]?.[name]) || "",
          ],
        ]),
      ),
    ),
  );
  function addParameter() {
    const name = newName.trim();
    if (edit({ type: "add-template-parameter", screenId: screen.id, name }))
      newName = "";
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
    if (disabled || renaming === null) return;
    if (
      edit({
        type: "rename-template-parameter",
        screenId: screen.id,
        name: renaming,
        newName: renamed.trim(),
      })
    )
      renaming = null;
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
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each template.instances as row, index (row.id)}
            <tr data-template-row={row.id}>
              <th scope="row">{index + 1}</th>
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
                  onclick={() =>
                    edit({
                      type: "duplicate-template-row",
                      screenId: screen.id,
                      rowId: row.id,
                    })}>複製</button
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
        onclick={() => edit({ type: "add-template-row", screenId: screen.id })}
        >行を追加</button
      >
      <button
        type="submit"
        disabled={disabled || !names.length || !template.instances.length}
        >表の値を適用</button
      >
    </div>
  </form>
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
