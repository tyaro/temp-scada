<script lang="ts">
  import * as m from "../paraglide/messages.js";
  import type { DisplayLocale } from "../localization.svelte";
  import { onMount, onDestroy } from "svelte";
  import {
    createPreviewFullscreen,
    type PreviewFullscreenState,
  } from "../preview-fullscreen";
  let {
    scope,
    locale = "ja",
    onactive,
    onmessage,
  }: {
    scope: string | null;
    locale?: DisplayLocale;
    onactive: (active: boolean) => void;
    onmessage: (message: string) => void;
  } = $props();
  let status = $state<PreviewFullscreenState>({
    supported: false,
    active: false,
    busy: false,
  });
  const controller = createPreviewFullscreen(
    {
      supported: () =>
        document.fullscreenEnabled &&
        typeof document.documentElement.requestFullscreen === "function",
      isTarget: () => document.fullscreenElement === document.documentElement,
      hasFullscreen: () => !!document.fullscreenElement,
      request: () => document.documentElement.requestFullscreen(),
      exit: () => document.exitFullscreen(),
    },
    (next) => (status = next),
    (message) => onmessage(message),
  );
  $effect(() => controller.setScope(scope));
  $effect(() => onactive(status.active));
  onMount(() => {
    controller.sync();
    document.addEventListener("fullscreenchange", controller.sync);
    return () =>
      document.removeEventListener("fullscreenchange", controller.sync);
  });
  onDestroy(controller.dispose);
  function shortcut(event: KeyboardEvent) {
    if (
      event.key !== "F11" ||
      event.isComposing ||
      event.ctrlKey ||
      event.metaKey ||
      event.altKey ||
      event.shiftKey ||
      (scope === null && !status.active)
    )
      return;
    event.preventDefault();
    if (!event.repeat) void controller.toggle();
  }
</script>

<svelte:window onkeydown={shortcut} />

{#if scope !== null || status.active}
  <button
    data-preview-fullscreen
    aria-label={status.active
      ? m.fullscreen_exit({}, { locale })
      : m.fullscreen_enter({}, { locale })}
    disabled={status.busy || (!status.supported && !status.active)}
    title={!status.supported
      ? m.fullscreen_unavailable({}, { locale })
      : status.active
        ? m.fullscreen_exit_hint({}, { locale })
        : m.fullscreen_enter_hint({}, { locale })}
    onclick={() => void controller.toggle()}
  >
    {status.busy
      ? m.fullscreen_busy({}, { locale })
      : status.active
        ? m.fullscreen_exit_esc({}, { locale })
        : m.fullscreen_enter({}, { locale })}
  </button>
{/if}
