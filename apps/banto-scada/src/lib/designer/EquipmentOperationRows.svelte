<script lang="ts">
  import { tick, untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import type { Project } from "../project";
  import type { SlotPresentation } from "../slot-presentation";
  import { resolveEquipmentSlot, type EquipmentContext } from "../symbol-slots";
  import {
    buildOperationRequest,
    checkOperationInput,
    confirmationBinding,
    confirmationContent,
    confirmationStale,
    operationRows,
    STALE_CONFIRMATION_TEXT,
    isModeRow,
    reasonText,
    selectedButtonIndex,
    stepOperationInput,
    type ConfirmationContent,
    type HubBinding,
    type OperationChoice,
    type OperationRow,
  } from "../operation";
  import {
    faceplateNotice,
    ipcErrorText,
    OPERATION_VIEW_REFRESH_MS,
    writeErrorText,
    operationTimeText,
    rowConditionText,
    rowStatus,
    type OperationHost,
    type OperationPlacement,
    type RowAnswer,
    type ViewState,
  } from "../operation-faceplate";
  import {
    equipmentFaceplatePanel,
    type FaceplateControlPart,
    type FaceplatePanel,
  } from "../faceplate-panel";
  import EquipmentFaceplatePanel from "./EquipmentFaceplatePanel.svelte";
  import EquipmentTagout from "./EquipmentTagout.svelte";
  import {
    createTagoutMirror,
    equipmentTagView,
    tagBlockText,
    type TagoutMirror,
    type TagoutSnapshot,
  } from "../tagout";

  /**
   * 標準 Faceplate の盤面と操作の行（段階3の運転操作 §8、#311 F4b）。操作の
   * host があるときに出す。確認の小窓・権限・実行記録・書ける条件は行ごとに
   * 今までの規則のまま。
   */
  let {
    equipmentId,
    project,
    equipmentContext,
    host,
    placement,
  }: {
    equipmentId: string;
    project: Project;
    equipmentContext: EquipmentContext;
    host: OperationHost;
    placement: OperationPlacement | null;
  } = $props();

  const equipment = $derived(
    project.equipment?.find((item) => item.id === equipmentId),
  );
  const rows = $derived(operationRows(project, equipmentId));
  /** 盤面（#311 F4b）。操作の行は盤面の段 5・段 7 と、その下の「その他の操作」に出す。 */
  const panel = $derived(
    equipmentFaceplatePanel(equipmentId, equipmentContext, rows),
  );
  let viewState = $state<ViewState>({ status: "loading" });
  let sending = $state(false);
  let answers = $state<Record<string, RowAnswer | undefined>>({});
  let inputs = $state<Record<string, string>>({});
  let inputErrors = $state<Record<string, string | undefined>>({});
  let pending = $state<{
    row: OperationRow;
    choice: OperationChoice;
    expectedValue: boolean | number;
    content: ConfirmationContent;
    /** 開いたときの読取りの Hub（§7.1 の 7）。模擬では無い。 */
    hub: HubBinding | undefined;
  } | null>(null);
  let cancelButton = $state<HTMLButtonElement>();
  /**
   * 確認を閉じたとき、開いた元が消えていたら焦点を返す先（モードの選択、#311 F4b）。
   * 確認ごとに決め直し、前の確認の戻り先を持ち越さない。
   */
  let confirmReturn: HTMLElement | null = null;
  /** 送信中も焦点を受けられる、小窓の中の固定の戻り先（操作の欄そのもの）。 */
  let rowsEl = $state<HTMLElement>();
  function confirmFallback() {
    return confirmReturn && !(confirmReturn as HTMLButtonElement).disabled
      ? confirmReturn
      : (rowsEl ?? null);
  }
  /**
   * 「実行」で閉じると開いた元のボタンも送信中で押せなくなり、Banto の焦点の
   * 戻しが届かない。戻しの後で焦点が落ちていたら操作の欄へ置く。
   */
  function keepFocusInside() {
    void tick().then(() =>
      requestAnimationFrame(() => {
        const active = document.activeElement;
        if (!active || active === document.body)
          confirmFallback()?.focus({ preventScroll: true });
      }),
    );
  }
  const uid = $props.id();
  /** 開いているモードの選択（段 7 の `chooser`）。slot ごと。 */
  let choosing = $state<Record<string, boolean>>({});

  /** 段 7: 今のモードのボタンを押すと選択肢を開き、選択中（無ければ先頭）へ移る。 */
  async function toggleChooser(slot: string, container: HTMLElement) {
    choosing[slot] = !choosing[slot];
    if (!choosing[slot]) return;
    await tick();
    const choices = container.querySelector<HTMLElement>("[data-mode-choices]");
    (
      choices?.querySelector<HTMLButtonElement>('[aria-pressed="true"]') ??
      choices?.querySelector<HTMLButtonElement>("button")
    )?.focus();
  }
  /** 選択の小窓の外を押すと閉じる（今のモードのボタン自身は toggle が扱う）。 */
  function closeOutside(event: PointerEvent) {
    const target = event.target as Element | null;
    if (target?.closest("[data-mode-choices], [data-mode-chooser]")) return;
    for (const slot of Object.keys(choosing)) choosing[slot] = false;
  }
  /** Esc で選択肢を閉じ、今のモードのボタンへ戻る。 */
  function closeChooser(slot: string, event: KeyboardEvent) {
    if (event.key !== "Escape" || !choosing[slot]) return;
    event.preventDefault();
    event.stopPropagation();
    choosing[slot] = false;
    (event.currentTarget as HTMLElement)
      .querySelector<HTMLButtonElement>("[data-mode-chooser]")
      ?.focus();
  }
  let issued = 0,
    reading = 0;

  async function refresh() {
    const ticket = ++issued;
    reading++;
    try {
      const view = await host.view(equipmentId);
      if (ticket === issued) viewState = { status: "ready", view };
    } catch (error) {
      if (ticket === issued)
        viewState = { status: "error", message: ipcErrorText(error) };
    } finally {
      reading--;
    }
  }
  // 親が小窓の枠を作り直すと prop の取得元も変わるので、値で比べて同じ機器なら
  // 照会と入力の誤りをやり直さない（小窓の寸法の変化で誤りが消えないように）。
  const equipmentKey = $derived(equipmentId);
  $effect(() => {
    equipmentKey;
    host;
    viewState = { status: "loading" };
    answers = {};
    inputErrors = {};
    // 模擬の host の view は Project と模擬の状態を同期で読むので、それを追わない
    // （追うと書込みのたびに入力の誤りまで消える。照会し直しは下の間隔と書込みの後）。
    void untrack(() => refresh());
  });
  // 配置が替わったら（同じ窓を別の配置や一覧から開き直したとき、#311 F5a の
  // レビュー）、前の配置で打った入力・誤り・確認・開いた選択を持ち越さない。
  // 同じ配置からの前面化では値が同じなので消さない。
  const placementKey = $derived(
    placement ? `${placement.screenId}\u0000${placement.objectId}` : "",
  );
  $effect(() => {
    placementKey;
    untrack(() => {
      inputs = {};
      inputErrors = {};
      pending = null;
      choosing = {};
    });
  });
  // 開いている間は照会し直す。ログイン・フェーズの遷移・ほかの書込みの終了
  // （busy）・送信中の行の確定は、この小窓の操作なしに変わるため（§8）。
  $effect(() => {
    equipmentKey;
    host;
    // 照会が終わる前に次を始めない（遅い応答が新しい照会で古い扱いになり、
    // いつまでも読込中のままになるのを避ける）。
    const timer = setInterval(() => {
      if (!reading) void refresh();
    }, OPERATION_VIEW_REFRESH_MS);
    return () => clearInterval(timer);
  });

  const notice = $derived(faceplateNotice(viewState, placement, sending, host));

  // 札掛け（equipment-tagout §7、#315 T3b）。写しは表示にだけ使い、書込みを
  // 止める判定は host が行う（§5）。小窓ごとに一覧を読み、知らせで読み直す。
  let tagSnapshot = $state.raw<TagoutSnapshot>({ kind: "loading" });
  let tagMirror: TagoutMirror | null = null;
  $effect(() => {
    const tagout = host.tagout;
    if (!tagout) return;
    const mirror = createTagoutMirror(tagout, (next) => (tagSnapshot = next));
    tagMirror = mirror;
    tagSnapshot = mirror.current();
    return () => {
      mirror.stop();
      if (tagMirror === mirror) tagMirror = null;
      tagSnapshot = { kind: "loading" };
    };
  });
  const tagView = $derived(
    host.tagout
      ? equipmentTagView(tagSnapshot, host.projectId, equipmentId)
      : null,
  );
  const tagBlock = $derived(tagView ? tagBlockText(tagView) : null);
  /** 操作の行を押せない理由。札が掛かっていれば札を先に出す。 */
  const blocked = $derived(
    tagView?.kind === "tagged" ? tagBlock : (notice.disabled ?? tagBlock),
  );
  /** 実 Hub の購読中のプレビューでは模擬の札も掛け外しできない（§8）。 */
  const SIMULATED_ON_HUB = "simulated_on_hub";
  const tagLocked = $derived(
    host.simulated &&
      viewState.status === "ready" &&
      viewState.view.blocked === SIMULATED_ON_HUB
      ? reasonText(SIMULATED_ON_HUB)
      : null,
  );
  const refreshTags = async () => {
    const mirror = tagMirror;
    if (!mirror) return false;
    await mirror.refresh();
    const now = mirror.current();
    return now.kind === "loaded" && now.tracking && !now.rereading;
  };
  const latestOf = (slot: string) =>
    viewState.status === "ready"
      ? (viewState.view.slots.find((item) => item.slot === slot)?.latest ??
        null)
      : null;
  const current = (row: Pick<OperationRow, "slotName" | "slotType">) =>
    resolveEquipmentSlot(
      equipmentId,
      row.slotName,
      row.slotType,
      equipmentContext,
    );
  /** 書ける条件（#311 F4a）で押せない理由の文。null は押せる。 */
  const conditionText = (row: OperationRow) => {
    const slot =
      viewState.status === "ready"
        ? viewState.view.slots.find((item) => item.slot === row.slotName)
        : undefined;
    // 札（確認の小窓の前の host の検査、#315 T2b）は書ける条件より先に出す。
    return rowConditionText(
      row,
      row.when ? current(row.when) : null,
      slot?.blocked,
      slot?.taggedOut,
    );
  };
  const rowDisabled = (row: OperationRow) =>
    !!blocked || conditionText(row) !== null;

  const goodNumber = (display: SlotPresentation) =>
    display.state === "good" && display.value.type === "number"
      ? display.value.value
      : null;

  /** ▲▼（F1b-2）: 入力欄を刻みだけ変える。書くのは今までどおり「設定」から。 */
  function stepInput(row: OperationRow, direction: 1 | -1) {
    const input = row.input;
    if (rowDisabled(row) || !input?.step) return;
    const result = stepOperationInput(
      inputs[row.slotName] ?? "",
      goodNumber(current(row)),
      direction,
      { min: input.min, max: input.max, step: input.step },
    );
    if (!result.ok) {
      // 起点が無い（入力欄が空で Good でない）ときは押せないので文は出さない。
      if (result.reason !== "no_value")
        inputErrors[row.slotName] = reasonText(result.reason);
      return;
    }
    inputErrors[row.slotName] = undefined;
    inputs[row.slotName] = result.text;
  }

  async function ask(
    row: OperationRow,
    choice: OperationChoice,
    returnTo: HTMLElement | null = null,
  ) {
    confirmReturn = returnTo;
    if (rowDisabled(row) || !equipment) return;
    let expectedValue: boolean | number;
    if ("buttonIndex" in choice) {
      const button = row.buttons[choice.buttonIndex];
      if (!button) return;
      expectedValue = button.value;
    } else {
      const parsed = checkOperationInput(project, placement, row, choice.input);
      if (!parsed.ok) {
        inputErrors[row.slotName] = reasonText(parsed.reason);
        return;
      }
      inputErrors[row.slotName] = undefined;
      expectedValue = parsed.value;
    }
    // 確認は開いたときの読取りの Hub に結び付ける。保留なら開かない（§7.1 の 7）。
    const hub = confirmationBinding(host);
    if (hub === null) return;
    pending = {
      row,
      choice,
      expectedValue,
      content: confirmationContent(equipment, row, current(row), choice),
      hub,
    };
    // Modal は開いたときに先頭（×）へ移す。既定のボタンは「取消」（§8）。
    await tick();
    cancelButton?.focus();
  }

  /**
   * チューニングの窓の表のセルから書けるか（#311 F5b）。入力を持つ数値の行で、
   * この盤面の行が今押せる（配置・権限・書ける条件・送信中を今の規則で見る）とき。
   */
  export function canEditInput(slot: string): boolean {
    const row = rows.find((item) => item.slotName === slot);
    return !!row?.input && row.slotType === "number" && !rowDisabled(row);
  }

  /**
   * 表のセルで打った値を、この盤面の行と同じ経路（入力の検査 → 確認の小窓 →
   * 「実行」）へ渡す（#311 F5b）。検査の誤りを返し、通れば確認の小窓を開く。
   * 確認を閉じたら焦点は `returnTo`（表）へ戻す。
   */
  export function submitInput(
    slot: string,
    text: string,
    returnTo: HTMLElement | null,
  ): string | undefined {
    const row = rows.find((item) => item.slotName === slot);
    if (!row || !canEditInput(slot)) return undefined;
    // ask は検査までを同期で済ませるので、戻った時点で誤りが分かる。
    void ask(row, { input: text }, returnTo);
    return inputErrors[slot];
  }

  /** 確認の間に Hub が変わった: 小窓を閉じ、送らずに理由を出す（新しい値で確認し直す）。 */
  function closeStale(target: NonNullable<typeof pending>) {
    pending = null;
    answers[target.row.slotName] = {
      kind: "error",
      message: STALE_CONFIRMATION_TEXT,
      value: target.expectedValue,
    };
  }
  $effect(() => {
    const target = pending;
    if (target && confirmationStale(host, target.hub))
      untrack(() => closeStale(target));
  });

  async function execute() {
    const target = pending;
    if (!target || !placement || sending) return;
    if (confirmationStale(host, target.hub)) {
      closeStale(target);
      return;
    }
    pending = null;
    sending = true;
    keepFocusInside();
    const slot = target.row.slotName;
    try {
      const result = await host.write(
        buildOperationRequest({
          projectId: host.projectId,
          projectDigest: host.projectDigest,
          screenId: placement.screenId,
          objectId: placement.objectId,
          equipmentId,
          slotName: slot,
          choice: target.choice,
          expectedValue: target.expectedValue,
          hub: target.hub,
        }),
      );
      answers[slot] = { kind: "result", result, atMs: Date.now() };
    } catch (error) {
      answers[slot] = {
        kind: "error",
        message: writeErrorText(error),
        value: target.expectedValue,
      };
    } finally {
      sending = false;
    }
    await refresh();
  }
</script>

<svelte:window onpointerdown={closeOutside} />

<!--
  part: "full" は見出し・操作・結果（その他の操作）、"stack" は段 7 の縦積みの
  大きいボタン、"chooser" は段 7 の今のモードのボタン 1 つと、押すと開く
  選択肢、"open" は開いた段 5 の行（見出しは行のボタン）、"status" は閉じた
  段 5 の行で、送信中・結果・応答を失った注意だけを残す（閉じても操作者に
  届くように。#454 オーナーのレビュー）。
-->
{#snippet controlsOf(slot: string, part: FaceplateControlPart)}
  {@const row = rows.find((item) => item.slotName === slot)}
  {@const head = part === "full"}
  {@const chooser = part === "chooser"}
  {@const showInputs = part !== "status"}
  {#if row}
    {@const display = current(row)}
    {@const selected = selectedButtonIndex(row, display)}
    {@const condition = conditionText(row)}
    {@const disabled = !!blocked || condition !== null}
    {@const status = rowStatus(
      latestOf(row.slotName),
      answers[row.slotName] ?? null,
      row,
    )}
    {#if showInputs || status?.notice || status?.texts.length}<div
        class="operation"
        class:stack={part === "stack"}
        data-operation-slot={row.slotName}
        data-operation-part={part}
        onkeydown={chooser
          ? (event) => closeChooser(row.slotName, event)
          : undefined}
        role={chooser ? "group" : undefined}
        class:chooser-host={chooser}
        aria-label={chooser ? row.label : undefined}
      >
        {#if chooser}
          {@const mode = panel?.modes.find((item) => item.name === slot)}
          {@const open = !!choosing[row.slotName] && !disabled}
          <!-- 段 7（§1）: 今のモードの文字のボタン。押すとモードの選択が開く。 -->
          <button
            type="button"
            class="chooser"
            class:open
            class:unavailable={mode?.state === "unavailable"}
            data-mode-chooser
            aria-expanded={open}
            aria-controls={`${uid}-${row.slotName}-choices`}
            title={disabled ? undefined : `${row.label}を選ぶ`}
            {disabled}
            onclick={(event) =>
              toggleChooser(
                row.slotName,
                (event.currentTarget as HTMLElement).parentElement!,
              )}
            aria-label={`${row.label}: ${mode?.text ?? display.text}`}
            ><span class="chooser-value"
              >{mode?.text ??
                display.text}{#if mode?.state === "unavailable"}<span
                  class="missing"
                  aria-hidden="true">!</span
                >{/if}</span
            ><span class="chevron" aria-hidden="true">{open ? "▴" : "▾"}</span
            ></button
          >
        {/if}
        {#if head}
          <div class="head">
            <strong>{row.label}</strong>
            <span class="value"
              >現在値 {display.text}{#if display.state !== "good"}
                · {display.label}{/if}</span
            >
          </div>
        {/if}
        {#if showInputs && (!chooser || (choosing[row.slotName] && !disabled))}<div
            class="controls"
            class:choices={chooser}
            id={chooser ? `${uid}-${row.slotName}-choices` : undefined}
            data-mode-choices={chooser ? "" : undefined}
          >
            {#each row.buttons as button (button.index)}
              <!-- モードの強調（F1b-2）。選択中も押せる（同じ値の書き直し）。 -->
              <button
                type="button"
                class:selected={selected === button.index}
                aria-pressed={isModeRow(row)
                  ? selected === button.index
                    ? "true"
                    : "false"
                  : undefined}
                {disabled}
                onclick={(event) => {
                  // 選択肢は閉じて消えるので、確認を閉じたら今のモードのボタンへ戻す。
                  const returnTo = chooser
                    ? ((event.currentTarget as HTMLElement)
                        .closest("[data-operation-slot]")
                        ?.querySelector<HTMLElement>("[data-mode-chooser]") ??
                      null)
                    : null;
                  choosing[row.slotName] = false;
                  void ask(row, { buttonIndex: button.index }, returnTo);
                }}>{button.label}</button
              >
            {/each}
            {#if row.input}
              <form
                onsubmit={(event) => {
                  event.preventDefault();
                  void ask(row, { input: inputs[row.slotName] ?? "" });
                }}
              >
                <input
                  type="text"
                  inputmode="decimal"
                  aria-label={`${row.label}（${row.input.min}〜${row.input.max}）`}
                  placeholder={`${row.input.min}〜${row.input.max}`}
                  {disabled}
                  bind:value={inputs[row.slotName]}
                  aria-invalid={inputErrors[row.slotName] ? "true" : undefined}
                />{#if row.input.step}
                  {@const noOrigin =
                    !(inputs[row.slotName] ?? "") &&
                    goodNumber(display) === null}
                  <button
                    type="button"
                    class="step"
                    data-operation-step="up"
                    aria-label={`${row.label}を増やす`}
                    title={`${row.input.step.size} 増やす`}
                    disabled={disabled || noOrigin}
                    onclick={() => stepInput(row, 1)}>▲</button
                  ><button
                    type="button"
                    class="step"
                    data-operation-step="down"
                    aria-label={`${row.label}を減らす`}
                    title={`${row.input.step.size} 減らす`}
                    disabled={disabled || noOrigin}
                    onclick={() => stepInput(row, -1)}>▼</button
                  >
                {/if}<button type="submit" {disabled}>設定</button>
              </form>
            {/if}
          </div>{/if}{#if showInputs}
          {#if condition !== null}<p class="condition" data-operation-condition>
              {condition}
            </p>{/if}
          {#if inputErrors[row.slotName]}<p class="error" role="alert">
              {inputErrors[row.slotName]}
            </p>{/if}{/if}
        {#if status?.notice}
          <!-- 応答を失った操作の注意。記録の最後の行とは分け、その行が変わっても消さない。 -->
          <p class="error" role="alert" data-operation-notice>
            {status.notice.text}{#if status.notice.value !== null}
              · 要求値 {status.notice.value}{/if}
          </p>
        {/if}
        {#if status?.texts.length}
          <p class="result" data-operation-result>
            {status.texts.join(" · ")}{#if status.value !== null}
              · 要求値 {status.value}{/if}{#if status.atMs !== null}
              · {operationTimeText(status.atMs)}{/if}{#if status.reason}
              · {status.reason}{/if}
          </p>
        {/if}
      </div>{/if}
  {/if}
{/snippet}

{#snippet operationNotices()}
  {#if rows.length}
    <div class="notices">
      {#if notice.banner}<p class="banner" role="status" data-operation-banner>
          {notice.banner}
        </p>{/if}
      {#if blocked}<p
          class="disabled"
          role="status"
          data-operation-disabled
          data-operation-tagout={blocked === tagBlock ? "true" : undefined}
        >
          {blocked}
        </p>{/if}
    </div>
  {/if}
{/snippet}

{#snippet tagCell()}
  {#if host.tagout && tagView}
    <EquipmentTagout
      view={tagView}
      host={host.tagout}
      projectId={host.projectId}
      projectDigest={host.projectDigest}
      {equipmentId}
      equipmentCode={equipment?.code ?? equipmentId}
      equipmentName={equipment?.name ?? ""}
      locked={tagLocked}
      refresh={refreshTags}
    />
  {/if}
{/snippet}

{#snippet body(panel: FaceplatePanel)}
  <EquipmentFaceplatePanel
    {panel}
    controls={rows.length ? controlsOf : undefined}
    notices={operationNotices}
    tag={host.tagout ? tagCell : undefined}
  />
  {#if panel.others.length}
    <!-- 盤面に出ない書ける slot（scale の無い数値など）も操作できるように残す。 -->
    <div class="others" role="group" aria-label="その他の操作">
      <h4>その他の操作</h4>
      {#each panel.others as slot (slot)}{@render controlsOf(
          slot,
          "full",
        )}{/each}
    </div>
  {/if}
{/snippet}

{#if panel}
  {#if rows.length}
    <section
      bind:this={rowsEl}
      tabindex="-1"
      class="operation-rows"
      aria-label="機器の操作"
      data-operation-blocked={blocked ? "true" : undefined}
    >
      {@render body(panel)}
    </section>
  {:else}
    {@render body(panel)}
  {/if}
{/if}

<Modal
  open={!!pending}
  title="操作の確認"
  onclose={() => (pending = null)}
  focusFallback={confirmFallback}
>
  {#if pending}
    {#if host.simulated}<p class="simulated-note" data-operation-simulated>
        模擬: Hub へは送らず、模擬値を変えます
      </p>{/if}
    <dl class="confirm">
      <dt>機器</dt>
      <dd>{pending.content.equipmentCode} · {pending.content.equipmentName}</dd>
      <dt>操作</dt>
      <dd>{pending.content.label}</dd>
      <dt>値</dt>
      <dd data-operation-confirm-value>
        {pending.content.currentText} → {pending.content.writeText}
      </dd>
      <dt>品質</dt>
      <dd>{pending.content.quality}</dd>
    </dl>
    <div class="actions">
      <button
        type="button"
        bind:this={cancelButton}
        onclick={() => (pending = null)}>取消</button
      ><button type="button" class="execute" onclick={execute}>実行</button>
    </div>
  {/if}
</Modal>

<style>
  .others {
    margin: 0 12px;
    border-top: 1px solid var(--banto-border);
    padding-top: 6px;
  }
  h4 {
    margin: 0 0 4px;
  }
  p {
    margin: 4px 0;
  }
  /* 盤面の一番下（段 8 の下）に小さく出す注意。 */
  .notices {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0 6px;
    padding: 4px 0 0;
    border-top: 1px solid var(--banto-border);
    font-size: 11px;
  }
  .notices p {
    margin: 2px 0;
  }
  .simulated-note {
    margin: 0 0 12px;
    color: var(--banto-text-muted);
  }
  .banner {
    padding: 4px 8px;
    border-radius: 4px;
    background: var(--banto-warning-bg, var(--banto-surface));
    color: var(--banto-text);
  }
  .disabled,
  .condition,
  .value {
    color: var(--banto-text-muted);
  }
  .error {
    color: var(--banto-danger, var(--banto-text));
  }
  .operation {
    padding: 4px 0;
    overflow-wrap: anywhere;
  }
  .others .operation + .operation,
  :global(.faceplate-panel .modes) .operation + .operation {
    border-top: 1px solid var(--banto-border);
  }
  .head {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }
  .value {
    font-variant-numeric: tabular-nums;
  }
  .controls,
  form {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 6px;
  }
  input {
    width: 8em;
  }
  /* モードの強調（F1b-2）: 選択中のボタンを塗る。 */
  .selected {
    background: var(--banto-primary-solid);
    border-color: var(--banto-primary-solid);
    color: var(--banto-on-solid);
    font-weight: bold;
  }
  .step {
    min-width: 2em;
  }
  /* 段 7 の縦積み（機器操作の盤面）: 幅いっぱいの大きいボタン。 */
  .stack .controls {
    flex-direction: column;
    gap: 4px;
  }
  .stack .controls button,
  .choices button {
    width: 100%;
    padding: 5px 8px;
    font-size: 13px;
    font-weight: 600;
  }
  /* 段 7 のモード（計器の盤面）: 今のモードの文字のボタン 1 つ。 */
  .chooser-host {
    position: relative;
  }
  .chooser {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    gap: 6px;
    width: 100%;
    padding: 4px 8px;
    border: 1px solid var(--banto-border-strong, var(--banto-border));
    border-radius: 3px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font: inherit;
    cursor: pointer;
  }
  .chooser:hover:not(:disabled),
  .chooser.open {
    background: var(--banto-surface-subtle);
  }
  .chooser:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
  .chooser:disabled {
    cursor: not-allowed;
    opacity: 0.6;
  }
  .chooser.unavailable {
    border-style: dashed;
  }
  .chooser-value {
    grid-column: 2;
    font-size: 14px;
    font-weight: 700;
    overflow-wrap: anywhere;
  }
  .chooser .chevron {
    grid-column: 3;
    justify-self: end;
    color: var(--banto-text-muted);
    font-size: 10px;
  }
  .missing {
    margin-left: 2px;
    color: var(--banto-caution);
  }
  /* 選択の小窓: 今のモードのボタンの上に浮かべ、盤面を押し下げない。 */
  .choices {
    position: absolute;
    right: 0;
    bottom: calc(100% + 4px);
    left: 0;
    z-index: 2;
    flex-direction: column;
    gap: 2px;
    padding: 4px;
    border: 1px solid var(--banto-border-strong, var(--banto-border));
    border-radius: 4px;
    background: var(--banto-surface);
    box-shadow: var(--banto-shadow-md, 0 4px 12px rgb(0 0 0 / 0.25));
  }
  .confirm {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 6px 12px;
    margin: 0 0 16px;
  }
  .confirm dt {
    color: var(--banto-text-muted);
  }
  .confirm dd {
    margin: 0;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
</style>
