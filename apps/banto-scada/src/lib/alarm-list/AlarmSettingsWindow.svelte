<script lang="ts">
  import { untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import type { AlarmSnapshot } from "../alarm-mirror";
  import * as m from "../paraglide/messages.js";
  import type { DisplayLocale } from "../localization.svelte";
  import {
    ALARM_SETTINGS_DEFAULTS,
    ALARM_SETTINGS_RANGES,
    ALARM_SETTINGS_READ_ONLY,
    alarmRetentionStatusText,
    alarmSettingsFieldLabel,
    alarmSettingsForm,
    alarmSettingsRangeText,
    alarmSettingsReasonText,
    alarmSettingsWarningText,
    alarmSoundFallbackText,
    alarmSoundLabel,
    isAlarmSettingsPermissionRefusal,
    validateAlarmSettingsForm,
    type AlarmSettingsField,
    type AlarmSettingsForm,
    type AlarmSettingsUnit,
    type AlarmSettingsView,
  } from "../alarm-settings";
  import { ProjectFileError, type AlarmFeed } from "../project-file-service";

  /**
   * 警報の端末設定の窓（docs/design/runtime/alarm-terminal-settings.md §7）。
   * 「保存」は保持と読み直しをまとめて保存し、音の操作はその場で host に送る。
   * 範囲は host が正で、画面は同じ規則で先に示す。
   */
  let {
    open,
    locale = null,
    feed,
    snapshot,
    onclose,
    onrefresh,
    focusFallback,
    soundImport = true,
  }: {
    open: boolean;
    /** 窓の言語（運転の言語）。Editor の入口から開いたときは null で日本語。 */
    locale?: DisplayLocale | null;
    feed?: AlarmFeed;
    snapshot: AlarmSnapshot | null;
    onclose: () => void;
    /** 変更の後に snapshot を取り直させる（`buzzerSound` を最新にする）。 */
    onrefresh: () => void;
    focusFallback?: () => HTMLElement | null | undefined;
    /**
     * 音のファイルを取り込む入口を出すか。Runtime の窓では出さない
     * （`alarm_sound_import` は Editor 専用。Runtime モード設計 §10-4）。
     */
    soundImport?: boolean;
  } = $props();

  const ui: DisplayLocale = $derived(locale ?? "ja");

  // 結果と理由は種類（host の理由の code）で持ち、出すときに文にする。
  let view = $state.raw<AlarmSettingsView | null>(null);
  let loadIssue = $state<string | null>(null);
  let form = $state<AlarmSettingsForm>(
    alarmSettingsForm(ALARM_SETTINGS_DEFAULTS),
  );
  /** 権限が無いなど、変更できない理由。値は読める。 */
  let lockedReason = $state<string | null>(null);
  let busy = $state(false);
  let saveIssue = $state<string | null>(null);
  let saveDone = $state(false);
  let soundIssue = $state<string | null>(null);
  let soundDone = $state<"import" | "reset" | "test" | null>(null);

  const validation = $derived(validateAlarmSettingsForm(form, ui));
  const errors = $derived<Partial<Record<AlarmSettingsField, string>>>(
    validation.ok ? {} : validation.errors,
  );
  const ringing = $derived(!!snapshot?.engine && snapshot.buzzer === "ringing");
  const canChange = $derived(!!view && !lockedReason && !busy);

  function reasonOf(error: unknown): string {
    if (error instanceof ProjectFileError) return error.reason;
    if (error instanceof Error) return error.message;
    return String(error);
  }

  /** 拒否の理由を返す。権限によるものなら以後は読むだけにする。 */
  function refused(error: unknown): string {
    const reason = reasonOf(error);
    if (isAlarmSettingsPermissionRefusal(reason)) lockedReason = reason;
    return reason;
  }

  function show(next: AlarmSettingsView) {
    view = next;
    form = alarmSettingsForm(next);
  }

  /** 種類を切り替えたら、隠れる側の値が範囲外のとき最後に読んだ値へ戻す。
   * host は両方の値を検査するので残す必要があるが、見えない誤りで「保存」を
   * 押せなくしない。 */
  function switchedKind(event: Event & { currentTarget: HTMLInputElement }) {
    // binding の更新と handler の順に頼らず、選んだ側をイベントから読む。
    const hidden = event.currentTarget.value === "days" ? "count" : "days";
    if (errors[hidden]) {
      form[hidden] = alarmSettingsForm(view ?? ALARM_SETTINGS_DEFAULTS)[hidden];
    }
  }

  /** 開閉のたびに進める。前に開いていたときの操作の結果（成功・失敗・
   * 終わり）は、いまの窓の入力や busy を変えない。host の操作は取り消さない。 */
  let generation = 0;

  async function load() {
    const read = feed?.alarmSettings;
    if (!read) return;
    const current = generation;
    busy = true;
    try {
      const next = await read();
      if (current === generation) show(next);
    } catch (error) {
      if (current === generation) {
        loadIssue = reasonOf(error);
      }
    } finally {
      if (current === generation) busy = false;
    }
  }

  // 開くたびに前の結果を捨てて読み直す。閉じたら前の操作の結果を捨てる。
  $effect(() => {
    if (!open) {
      generation += 1;
      return;
    }
    untrack(() => {
      generation += 1;
      busy = false;
      view = null;
      loadIssue = null;
      saveIssue = soundIssue = soundDone = null;
      saveDone = false;
      lockedReason =
        feed?.setAlarmSettings &&
        (!soundImport || feed.importAlarmSound) &&
        feed.resetAlarmSound
          ? null
          : ALARM_SETTINGS_READ_ONLY;
      void load();
    });
  });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const write = feed?.setAlarmSettings;
    if (!write || !validation.ok || !canChange) return;
    const current = generation;
    busy = true;
    saveIssue = null;
    saveDone = false;
    try {
      const next = await write(validation.settings);
      if (current === generation) {
        show(next);
        saveDone = true;
      }
    } catch (error) {
      if (current === generation) saveIssue = refused(error);
    } finally {
      if (current === generation) busy = false;
      onrefresh();
    }
  }

  async function soundAction(
    action: "import" | "reset" | "test",
  ): Promise<void> {
    if (!feed) return;
    const current = generation;
    busy = true;
    soundIssue = soundDone = null;
    try {
      if (action === "test") {
        await feed.testAlarmSound?.();
        if (current === generation) {
          soundDone = action;
        }
      } else {
        const next =
          action === "import"
            ? await feed.importAlarmSound?.(ui)
            : await feed.resetAlarmSound?.();
        if (next && current === generation) {
          // 音の変更では保持・読み直しの入力中の値を残す。
          view = next;
          soundDone = action;
        }
      }
    } catch (error) {
      if (current === generation) soundIssue = refused(error);
    } finally {
      if (current === generation) busy = false;
      if (action !== "test") onrefresh();
    }
  }
</script>

{#snippet field(
  name: AlarmSettingsField,
  label: string,
  unit: AlarmSettingsUnit,
  hint: string,
)}
  <label class="banto-field banto-field--stacked"
    ><span class="banto-field-label"
      >{alarmSettingsFieldLabel(label, unit, ui)}</span
    ><input
      class="banto-field-control"
      {name}
      inputmode="numeric"
      bind:value={form[name]}
      disabled={!canChange}
      aria-invalid={!!errors[name]}
      aria-describedby={`alarm-settings-${name}-hint`}
    /><small id={`alarm-settings-${name}-hint`} class:error={!!errors[name]}
      >{errors[name] ?? hint}</small
    ></label
  >
{/snippet}

<div class="language" lang={ui}>
  <Modal
    {open}
    title={m.alarm_settings_title({}, { locale: ui })}
    width="640px"
    messages={{ overlayClose: () => m.ui_overlay_close({}, { locale: ui }) }}
    {onclose}
    {focusFallback}
  >
    <form
      class="alarm-settings"
      aria-label={m.alarm_settings_title({}, { locale: ui })}
      data-alarm-settings
      onsubmit={save}
      oninput={() => {
        saveIssue = null;
        saveDone = false;
      }}
    >
      <p class="lead">{m.alarm_settings_lead({}, { locale: ui })}</p>
      {#if loadIssue}<p class="notice" role="alert">
          {alarmSettingsReasonText(loadIssue, ui)}
        </p>{/if}
      {#if lockedReason}
        <p class="notice" role="status" data-alarm-settings-locked>
          {m.alarm_settings_locked(
            { reason: alarmSettingsReasonText(lockedReason, ui) },
            { locale: ui },
          )}
        </p>
      {/if}
      {#each view?.warnings ?? [] as warning (warning)}
        <p class="notice" role="status" data-alarm-settings-warning>
          {alarmSettingsWarningText(warning, ui)}
        </p>
      {/each}

      <fieldset>
        <legend>{m.alarm_settings_retention({}, { locale: ui })}</legend>
        <div
          class="kinds"
          role="radiogroup"
          aria-label={m.alarm_settings_retention_kind({}, { locale: ui })}
        >
          <label
            ><input
              type="radio"
              name="kind"
              value="days"
              bind:group={form.kind}
              onchange={switchedKind}
              disabled={!canChange}
            />
            {m.alarm_settings_by_days({}, { locale: ui })}</label
          >
          <label
            ><input
              type="radio"
              name="kind"
              value="count"
              bind:group={form.kind}
              onchange={switchedKind}
              disabled={!canChange}
            />
            {m.alarm_settings_by_count({}, { locale: ui })}</label
          >
        </div>
        <div class="fields">
          {#if form.kind === "days"}
            {@render field(
              "days",
              m.alarm_settings_days({}, { locale: ui }),
              "days",
              alarmSettingsRangeText(ALARM_SETTINGS_RANGES.days, "days", ui),
            )}
          {:else}
            {@render field(
              "count",
              m.alarm_settings_count({}, { locale: ui }),
              "count",
              alarmSettingsRangeText(ALARM_SETTINGS_RANGES.count, "count", ui),
            )}
          {/if}
        </div>
        <p role="status" data-alarm-retention-status>
          {view
            ? alarmRetentionStatusText(view.retentionStatus, ui)
            : m.alarm_settings_loading({}, { locale: ui })}
        </p>
        <p class="hint">
          {m.alarm_settings_active_kept({}, { locale: ui })}
        </p>
      </fieldset>

      <fieldset>
        <legend>{m.alarm_settings_reread({}, { locale: ui })}</legend>
        <div class="fields">
          {@render field(
            "intervalSec",
            m.alarm_settings_interval({}, { locale: ui }),
            "seconds",
            alarmSettingsRangeText(
              ALARM_SETTINGS_RANGES.intervalSec,
              "seconds",
              ui,
            ),
          )}
          {@render field(
            "timeoutSec",
            m.alarm_settings_timeout({}, { locale: ui }),
            "seconds",
            m.alarm_settings_timeout_hint({}, { locale: ui }),
          )}
          {@render field(
            "failureLimitSec",
            m.alarm_settings_failure_limit({}, { locale: ui }),
            "seconds",
            m.alarm_settings_failure_limit_hint({}, { locale: ui }),
          )}
          {@render field(
            "reconnectFailures",
            m.alarm_settings_reconnect({}, { locale: ui }),
            "times",
            alarmSettingsRangeText(
              ALARM_SETTINGS_RANGES.reconnectFailures,
              "times",
              ui,
            ),
          )}
        </div>
        <p class="hint">
          {m.alarm_settings_reread_note({}, { locale: ui })}
        </p>
      </fieldset>

      <fieldset>
        <legend>{m.alarm_settings_sound({}, { locale: ui })}</legend>
        <p role="status" data-alarm-sound>
          {m.alarm_settings_sound_now(
            {},
            { locale: ui },
          )}{#if view}{#each alarmSoundLabel(view.sound, ui) as part}{#if part.recorded}<span
                  lang="">{part.text}</span
                >{:else}{part.text}{/if}{/each}{:else}{m.alarm_settings_loading(
              {},
              { locale: ui },
            )}{/if}
        </p>
        {#if view?.soundFallback}
          <p class="notice" role="status" data-alarm-sound-fallback>
            {alarmSoundFallbackText(view.soundFallback, ui)}
          </p>
        {/if}
        <p class="hint">
          {#if soundImport}{m.alarm_settings_sound_import_note(
              {},
              { locale: ui },
            )}{/if}
          {m.alarm_settings_sound_note({}, { locale: ui })}
        </p>
        <div class="actions sound">
          {#if soundImport}
            <button
              type="button"
              disabled={!canChange}
              onclick={() => soundAction("import")}
              >{m.alarm_settings_sound_choose({}, { locale: ui })}</button
            >
          {/if}
          <button
            type="button"
            disabled={!canChange || view?.sound.kind !== "custom"}
            onclick={() => soundAction("reset")}
            >{m.alarm_settings_sound_reset({}, { locale: ui })}</button
          >
          <button
            type="button"
            disabled={!feed?.testAlarmSound || busy || ringing}
            title={ringing
              ? m.alarm_settings_sound_ringing({}, { locale: ui })
              : undefined}
            onclick={() => soundAction("test")}
            >{m.alarm_settings_sound_test({}, { locale: ui })}</button
          >
        </div>
        {#if ringing}
          <p class="hint" data-alarm-sound-ringing>
            {m.alarm_settings_sound_ringing({}, { locale: ui })}
          </p>
        {/if}
        {#if soundIssue}<p class="notice" role="alert">
            {alarmSettingsReasonText(soundIssue, ui)}
          </p>{/if}
        {#if soundDone}<p role="status" data-alarm-sound-done>
            {soundDone === "import"
              ? m.alarm_settings_sound_imported({}, { locale: ui })
              : soundDone === "reset"
                ? m.alarm_settings_sound_was_reset({}, { locale: ui })
                : m.alarm_settings_sound_tested({}, { locale: ui })}
          </p>{/if}
      </fieldset>

      {#if saveIssue}<p class="notice" role="alert">
          {alarmSettingsReasonText(saveIssue, ui)}
        </p>{/if}
      {#if saveDone}<p role="status" data-alarm-settings-saved>
          {m.alarm_settings_saved({}, { locale: ui })}
        </p>{/if}
      <div class="actions">
        <span class="hint"
          >{m.alarm_settings_save_note({}, { locale: ui })}</span
        >
        <button type="submit" disabled={!canChange || !validation.ok}
          >{m.alarm_settings_save({}, { locale: ui })}</button
        >
      </div>
    </form>
  </Modal>
</div>

<style>
  .language {
    display: contents;
  }
  .alarm-settings {
    display: grid;
    gap: 0.75rem;
  }
  p {
    margin: 0;
    line-height: 1.6;
  }
  .lead,
  .hint {
    color: var(--banto-text-muted, inherit);
  }
  fieldset {
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    padding: 0.75rem;
    display: grid;
    gap: 0.6rem;
    margin: 0;
  }
  legend {
    font-weight: 600;
    padding: 0 0.25rem;
  }
  .kinds {
    display: flex;
    gap: 1.25rem;
  }
  .fields {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0.8rem;
  }
  small {
    color: var(--banto-text-muted, inherit);
  }
  small.error,
  [role="alert"] {
    color: var(--banto-danger, #dc2626);
  }
  .notice {
    border-left: 3px solid var(--banto-warning, #d97706);
    padding-left: 0.5rem;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
  .actions .hint {
    margin-right: auto;
    align-self: center;
    font-size: 0.85em;
  }
  .actions.sound {
    justify-content: flex-start;
  }
  button {
    border: 1px solid var(--banto-border);
    background: var(--banto-surface);
    color: var(--banto-text);
    padding: 7px 14px;
    border-radius: 4px;
    cursor: pointer;
    font: inherit;
  }
  button:disabled {
    cursor: not-allowed;
    opacity: 0.55;
  }
  button[type="submit"] {
    background: var(--banto-primary-solid);
    color: var(--banto-on-solid);
  }
  button[type="submit"]:hover:not(:disabled) {
    background: var(--banto-primary-solid-hover);
  }
  button:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
</style>
