<script lang="ts">
  import type { EditCommand } from "../editor";
  import { frameScreenIds } from "../operator-frame";
  import type { PageListShape, Project, Screen } from "../project";
  // 画面の一覧に並べる画面（#536 T4）。足す・外す・並べ替えるたびに確定する。
  let {
    project,
    pageScreens,
    screenId,
    objectId,
    shape,
    disabled,
    edit,
  }: {
    project: Project;
    /** 展開後の画面（行のページの名前を引く）。 */
    pageScreens: readonly Screen[];
    screenId: string;
    objectId: string;
    shape: PageListShape;
    disabled: boolean;
    edit: (command: EditCommand) => boolean;
  } = $props();
  const label = (screen: Screen) =>
    screen.template
      ? `${screen.name}（ひな形・${screen.template.instances.length} ページ）`
      : screen.name;
  const names = $derived(
    new Map(
      [...pageScreens, ...project.screens].map((screen) => [
        screen.id,
        label(screen),
      ]),
    ),
  );
  const framed = $derived(frameScreenIds(project.operatorFrame));
  const candidates = $derived(
    project.screens.filter(
      ({ id }) => !framed.has(id) && !shape.screenIds.includes(id),
    ),
  );
  const set = (pageListScreens: string[]) =>
    edit({ type: "update", screenId, objectId, patch: { pageListScreens } });
  function move(index: number, step: -1 | 1) {
    const ids = [...shape.screenIds];
    [ids[index], ids[index + step]] = [ids[index + step], ids[index]];
    set(ids);
  }
</script>

<div class="page-list-screens" role="group" aria-label="並べる画面">
  <h4>並べる画面</h4>
  {#if shape.screenIds.length}
    <ol>
      {#each shape.screenIds as id, index (id)}
        {@const name = names.get(id) ?? "見つからない画面"}
        <li>
          <span>{name}</span>
          <button
            type="button"
            disabled={disabled || index === 0}
            aria-label={`「${name}」を上へ`}
            onclick={() => move(index, -1)}>上へ</button
          >
          <button
            type="button"
            disabled={disabled || index === shape.screenIds.length - 1}
            aria-label={`「${name}」を下へ`}
            onclick={() => move(index, 1)}>下へ</button
          >
          <button
            type="button"
            {disabled}
            aria-label={`「${name}」を一覧から外す`}
            onclick={() => set(shape.screenIds.filter((other) => other !== id))}
            >外す</button
          >
        </li>
      {/each}
    </ol>
  {:else}
    <p>まだ画面がありません。下の欄から選んでください。</p>
  {/if}
  <select
    aria-label="一覧に足す画面"
    disabled={disabled || !candidates.length}
    value=""
    onchange={(event) => {
      const { value } = event.currentTarget;
      event.currentTarget.value = "";
      if (value) set([...shape.screenIds, value]);
    }}
  >
    <option value=""
      >{candidates.length ? "画面を足す…" : "足せる画面はありません"}</option
    >
    {#each candidates as screen (screen.id)}<option value={screen.id}
        >{label(screen)}</option
      >{/each}
  </select>
  <p>
    ひな形の画面は、表の行のページをすべて並べます。行を足すと、ボタンも増えます。
  </p>
</div>

<style>
  .page-list-screens {
    display: grid;
    gap: 6px;
    font-size: 12px;
  }
  h4 {
    margin: 0;
    font-size: 12px;
  }
  ol {
    max-height: 30vh;
    margin: 0;
    padding: 0;
    overflow: auto;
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
  p {
    margin: 0;
  }
</style>
