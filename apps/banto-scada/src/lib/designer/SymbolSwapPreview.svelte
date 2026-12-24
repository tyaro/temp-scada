<script lang="ts">
  import { tick } from "svelte";
  import type { Project, ScreenObject } from "../project";
  import {
    planSymbolSwap,
    samePlan,
    type SymbolSwapPlan,
  } from "../symbol-text";
  // 差し替えで配置の文言がどの宣言へ移り、どれが消えるかを、選んだ時点で示す（#345 A3）。
  // 示した計画をフォームに持たせ、適用のときにそのまま命令へ渡す。
  let { project, object }: { project: Project; object: ScreenObject } =
    $props();
  let section = $state<HTMLElement>();
  let candidate = $state("");
  let confirmed = $state.raw<SymbolSwapPlan>();
  const current = $derived(
    object.shape.type === "symbol" ? object.shape.symbolId : "",
  );
  const plan = $derived(
    candidate && candidate !== current
      ? planSymbolSwap(project, object, candidate)
      : undefined,
  );
  const lost = $derived(
    plan?.values.filter(({ target }) => target === undefined).length ?? 0,
  );
  const agreed = $derived(!!plan && !!confirmed && samePlan(confirmed, plan));
  const changed = $derived(!!plan && !!confirmed && !agreed);
  const nameOf = (id: string) =>
    project.symbols.find((item) => item.id === id)?.name ?? "";
  function read() {
    const select = section?.closest("form")?.elements.namedItem("symbolId");
    if (!(select instanceof HTMLSelectElement)) return;
    if (candidate !== select.value) confirmed = undefined;
    candidate = select.value;
  }
  $effect(() => {
    const form = section?.closest("form");
    for (const type of ["change", "reset"]) form?.addEventListener(type, read);
    return () => {
      for (const type of ["change", "reset"])
        form?.removeEventListener(type, read);
      delete form?.dataset.symbolSwap;
    };
  });
  $effect(() => {
    void object;
    void project;
    void tick().then(read);
  });
  $effect(() => {
    const form = section?.closest("form");
    if (!form) return;
    if (plan && (!lost || agreed))
      form.dataset.symbolSwap = JSON.stringify(plan);
    else delete form.dataset.symbolSwap;
  });
</script>

<section
  bind:this={section}
  aria-label="差し替えたときの配置ごとの文言"
  hidden={!plan?.values.length}
>
  {#if plan?.values.length}
    <p>
      「{nameOf(
        plan.to,
      )}」へ差し替えると、この配置に入れた文言は次のようになります。
    </p>
    <ul>
      {#each plan.values as { argumentId, name, target, value } (argumentId)}
        <li data-symbol-swap={target === undefined ? "lost" : "moved"}>
          <strong>{name}</strong>
          <span class="text">{value.text || "（文字を出さない）"}</span>
          {#each Object.values(value.textTranslations ?? {}) as translation}<span
              class="text">訳: {translation}</span
            >{/each}
          <span
            >{target === undefined
              ? "→ 消えます（同じ名前が差し替え先にありません）"
              : "→ 同じ名前へ移します"}</span
          >
        </li>
      {/each}
    </ul>
    {#if changed}<p role="alert">
        確かめた後に内容が変わりました。もう一度確かめてください。
      </p>{/if}
    {#if lost}
      <!-- 確かめた印は draft の値ではないので、フォームの欄に数えない（form 属性で外す）。 -->
      <label
        ><input
          type="checkbox"
          form=""
          checked={agreed}
          onchange={(event) =>
            (confirmed = event.currentTarget.checked ? plan : undefined)}
        /><span>{lost} 件の文言が消えることを確かめた</span></label
      >
    {/if}
  {/if}
</section>

<style>
  section {
    grid-column: 1 / -1;
    display: grid;
    gap: 6px;
    padding: 8px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    font-size: 12px;
  }
  section[hidden] {
    display: none;
  }
  p {
    margin: 0;
  }
  ul {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    gap: 2px;
    overflow-wrap: anywhere;
  }
  .text {
    white-space: pre-wrap;
  }
  [data-symbol-swap="lost"] span:last-child,
  [role="alert"] {
    color: var(--banto-danger);
  }
  label {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  label input {
    width: auto;
  }
</style>
