<script lang="ts">
  import type { FaceplateBar } from "../faceplate-bars";
  import { levelFillRect } from "../level";
  let { bars }: { bars: readonly FaceplateBar[] } = $props();
  const WIDTH = 28,
    HEIGHT = 120;
  // Same marks as a level shape (Primitive.svelte): gray dashed when missing,
  // amber with an arrow at the clipped end when out of range.
  const UNAVAILABLE = "#9ca3af",
    OUT_OF_RANGE = "#f59e0b";
</script>

{#if bars.length}
  <div class="bars" role="group" aria-label="機器の計器の棒">
    {#each bars as bar (bar.name)}
      {@const level = bar.level}
      {@const marker =
        level.state === "unavailable" ? UNAVAILABLE : OUT_OF_RANGE}
      <div
        class="bar"
        data-faceplate-bar={bar.name}
        data-level-state={level.state}
        data-level-simulated={level.simulated ? "" : undefined}
      >
        <div class="heading">{bar.heading}</div>
        <svg
          width={WIDTH}
          height={HEIGHT}
          viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
          role="img"
          aria-label={`${bar.heading} · ${level.description}`}
          ><title>{bar.heading} · {level.description}</title>
          <rect class="track" width={WIDTH} height={HEIGHT} />
          {#if level.fraction !== undefined}
            <rect
              class="fill"
              data-level-fill
              {...levelFillRect(WIDTH, HEIGHT, "up", level.fraction)}
              fill-opacity={level.simulated ? 0.55 : 1}
            />
            {#if level.simulated}<rect
                class="sim"
                x="0.5"
                y="0.5"
                width={WIDTH - 1}
                height={HEIGHT - 1}
                stroke-dasharray="4 3"
              />{/if}
          {:else}
            <rect
              data-level-marker
              x="0.5"
              y="0.5"
              width={WIDTH - 1}
              height={HEIGHT - 1}
              fill="none"
              stroke={marker}
              stroke-width="2"
              stroke-dasharray={level.state === "unavailable"
                ? "4 3"
                : undefined}
            />
            {#if level.state !== "unavailable"}
              {@const size = WIDTH * 0.5}
              <polygon
                fill={marker}
                points={level.state === "high"
                  ? `${WIDTH / 2},0 ${WIDTH / 2 - size / 2},${size} ${WIDTH / 2 + size / 2},${size}`
                  : `${WIDTH / 2},${HEIGHT} ${WIDTH / 2 - size / 2},${HEIGHT - size} ${WIDTH / 2 + size / 2},${HEIGHT - size}`}
              />{/if}
          {/if}
        </svg>
        <div class="value" data-faceplate-value>
          {bar.value}{#if bar.unit && level.state !== "unavailable"}{" "}<span
              class="unit"
              data-faceplate-unit>{bar.unit}</span
            >{/if}
        </div>
      </div>
    {/each}
  </div>
{/if}

<style>
  .bars {
    display: flex;
    /* 狭い小窓（幅 320px 未満）では 4 本が横に収まらないので折り返す。 */
    flex-wrap: wrap;
    gap: 8px 12px;
    margin: 0 0 8px;
    padding: 8px 0;
    border-top: 1px solid var(--banto-border);
  }
  .bar {
    display: grid;
    justify-items: center;
    gap: 4px;
    min-width: 56px;
    max-width: 96px;
  }
  .heading,
  .value {
    text-align: center;
    overflow-wrap: anywhere;
  }
  .heading {
    font-weight: 600;
  }
  .value {
    font-variant-numeric: tabular-nums;
  }
  .unit {
    color: var(--banto-text-muted);
  }
  .track {
    fill: var(--banto-surface-subtle);
    stroke: var(--banto-border);
  }
  .fill {
    fill: var(--banto-primary-solid);
  }
  .sim {
    fill: none;
    stroke: var(--banto-primary-solid);
  }
</style>
