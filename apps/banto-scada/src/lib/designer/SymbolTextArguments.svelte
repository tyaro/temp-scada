<script lang="ts">
  import type { Project, SymbolDefinition } from "../project";
  import type { EditCommand } from "../editor";
  import { placementLabel } from "../placement-label";
  import {
    planTextArgumentRemoval,
    samePlan,
    textArgumentUsages,
    type TextArgumentRemoval,
  } from "../symbol-text";
  import type { createDraftGuard } from "./drafts.svelte";
  // 「配置ごとの文言」の宣言の一覧（#345 A3）。仕様: docs/design/graphics/symbol-text-argument.md
  let {
    project,
    definition,
    generation,
    drafts,
    onsubmit,
    oncommand,
  }: {
    project: Project;
    definition: SymbolDefinition;
    generation: number;
    drafts: ReturnType<typeof createDraftGuard>;
    onsubmit: (event: SubmitEvent) => void;
    oncommand: (
      command: EditCommand,
      form?: undefined,
      onerror?: (message: string) => void,
    ) => unknown;
  } = $props();
  const LIMIT = 16;
  const list = $derived(definition.textArguments ?? []);
  let composing = false;
  function inputKey(event: KeyboardEvent) {
    if (
      event.key === "Enter" &&
      (composing || event.isComposing || event.keyCode === 229)
    )
      event.preventDefault();
  }
  function submit(event: SubmitEvent) {
    if (composing) event.preventDefault();
    else onsubmit(event);
  }
  /** 今見せている、消える文言の一覧。実行するときに今の Project と照らす。 */
  let confirming = $state.raw<TextArgumentRemoval>();
  let changed = $state(false);
  const removalOf = (argumentId: string) =>
    planTextArgumentRemoval(project, definition.id, argumentId);
  function ask(argumentId: string) {
    changed = false;
    const plan = removalOf(argumentId);
    if (!plan) return;
    if (plan.values.length) confirming = plan;
    else remove(plan);
  }
  function askAgain(argumentId: string) {
    confirming = removalOf(argumentId);
    changed = !!confirming;
  }
  function remove(plan: TextArgumentRemoval) {
    const { argumentId } = plan;
    const current = removalOf(argumentId);
    if (!current || !samePlan(plan, current)) return askAgain(argumentId);
    // 未適用の入力を先に確定する間に変わったときは、命令が断る。
    oncommand(
      {
        type: "remove-text-argument",
        symbolId: definition.id,
        argumentId,
        confirmed: plan,
      },
      undefined,
      () => askAgain(argumentId),
    );
  }
  const placement = (objectId: string) => {
    for (const screen of project.screens) {
      const object = screen.objects.find(({ id }) => id === objectId);
      if (object)
        return `${screen.name} · ${placementLabel(object, project.symbols)}`;
    }
    return "";
  };
</script>

<section aria-label="配置ごとの文言">
  <h3>配置ごとの文言</h3>
  <p>
    同じ定義でも、画面に置いた配置ごとに変えられる文言です。文字を選び、「表示元」（図形の文字は「文言の使い方」）で割り当てます。
  </p>
  <form
    use:drafts.track={{ argumentName: "" }}
    data-editor-form="text-argument"
    data-explicit-apply
    data-argument-action="create"
    data-symbol-id={definition.id}
    data-target-key={`${generation}:${definition.id}`}
    aria-label="配置ごとの文言を追加"
    oncompositionstart={() => (composing = true)}
    oncompositionend={() => (composing = false)}
    onsubmit={submit}
  >
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label">名前</span><input
        class="banto-field-control"
        name="argumentName"
        required
        maxlength="80"
        placeholder="行き先"
        onkeydown={inputKey}
      /></label
    >
    <button type="submit" disabled={list.length >= LIMIT}>追加</button>
  </form>
  {#each list as argument, index (argument.id)}
    {@const usages = textArgumentUsages(definition, argument.id)}
    {@const values = removalOf(argument.id)?.values.length ?? 0}
    <section class="row" aria-label={`配置ごとの文言 ${argument.name}`}>
      <form
        use:drafts.track={{ argumentName: argument.name }}
        data-editor-form="text-argument"
        data-argument-action="update"
        data-argument-id={argument.id}
        data-symbol-id={definition.id}
        data-target-key={`${generation}:${definition.id}`}
        aria-label={`配置ごとの文言 ${argument.name} の名前`}
        oncompositionstart={() => (composing = true)}
        oncompositionend={() => (composing = false)}
        onsubmit={submit}
      >
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">名前</span><input
            class="banto-field-control"
            name="argumentName"
            required
            maxlength="80"
            onkeydown={inputKey}
          /></label
        >
        <button type="submit">名前を適用</button>
      </form>
      <p>
        {usages.length
          ? `定義の中の文字 ${usages.length} 件で使用中（${usages.map((object) => placementLabel(object, project.symbols)).join("、")}）。削除は、先に文字から外してください。`
          : "定義の中の文字では使っていません。"}{values
          ? ` ${values} 配置に文言が入っています。`
          : ""}
      </p>
      <div class="actions">
        <button
          type="button"
          aria-label={`${argument.name} を上へ`}
          disabled={index === 0}
          onclick={() =>
            oncommand({
              type: "move-text-argument",
              symbolId: definition.id,
              argumentId: argument.id,
              direction: "up",
            })}>上へ</button
        >
        <button
          type="button"
          aria-label={`${argument.name} を下へ`}
          disabled={index === list.length - 1}
          onclick={() =>
            oncommand({
              type: "move-text-argument",
              symbolId: definition.id,
              argumentId: argument.id,
              direction: "down",
            })}>下へ</button
        >
        <button
          type="button"
          aria-label={`${argument.name} を削除`}
          disabled={usages.length > 0}
          onclick={() => ask(argument.id)}>削除</button
        >
      </div>
      {#if confirming?.argumentId === argument.id && !usages.length}
        {@const plan = confirming}
        <div
          class="confirm"
          role="group"
          aria-label={`配置ごとの文言 ${plan.name} の削除の確認`}
        >
          {#if changed}<p role="alert">
              確かめた後に内容が変わりました。もう一度確かめてください。
            </p>{/if}
          <p>
            「{plan.name}」を削除します。{plan.values.length
              ? `${plan.values.length} 配置に入れた文言も消えます。`
              : "文言を入れた配置はありません。"}
          </p>
          <ul>
            {#each plan.values as { objectId, value } (objectId)}<li>
                <span>{placement(objectId)}</span>
                <span class="text">{value.text || "（文字を出さない）"}</span>
                {#each Object.values(value.textTranslations ?? {}) as translation}<span
                    class="text">訳: {translation}</span
                  >{/each}
              </li>{/each}
          </ul>
          <div class="actions">
            <button type="button" onclick={() => (confirming = undefined)}
              >やめる</button
            >
            <button type="button" class="danger" onclick={() => remove(plan)}
              >{plan.values.length ? "文言ごと削除" : "削除する"}</button
            >
          </div>
        </div>
      {/if}
    </section>
  {/each}
</section>

<style>
  section,
  form,
  .confirm {
    display: grid;
    gap: 6px;
    min-width: 0;
  }
  h3 {
    font-size: 12px;
    margin: 8px 0 0;
  }
  p,
  li {
    font-size: 11px;
    color: var(--banto-text-muted);
    margin: 0;
    overflow-wrap: anywhere;
  }
  label {
    display: grid;
    gap: 4px;
    font-size: 12px;
  }
  button,
  input {
    width: 100%;
    min-width: 0;
    box-sizing: border-box;
    font: inherit;
    font-size: 12px;
    color: var(--banto-text);
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    padding: 7px;
    background: var(--banto-bg);
  }
  button {
    cursor: pointer;
    background: var(--banto-surface);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  button:focus-visible,
  input:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
  .row {
    border-top: 1px solid var(--banto-border);
    padding-top: 8px;
  }
  .actions {
    display: flex;
    gap: 6px;
  }
  .confirm {
    padding: 8px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
  }
  .confirm ul {
    display: grid;
    gap: 6px;
    max-height: 200px;
    margin: 0;
    padding: 0;
    overflow: auto;
    list-style: none;
  }
  .confirm li {
    display: grid;
    gap: 2px;
  }
  .confirm .text {
    color: var(--banto-text);
    white-space: pre-wrap;
  }
  .danger,
  [role="alert"] {
    color: var(--banto-danger);
  }
</style>
