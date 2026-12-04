<script lang="ts">
  import type { FaceplateBar } from "../faceplate-bars";
  import { levelFillRect } from "../level";
  let {
    bars,
    direction = "up",
  }: {
    bars: readonly FaceplateBar[];
    /** "up": the vertical bars (step 4). "right": the horizontal bars (step 6). */
    direction?: "up" | "right";
  } = $props();
  const vertical = $derived(direction === "up");
  const WIDTH = $derived(vertical ? 28 : 200),
    HEIGHT = $derived(vertical ? 120 : 16);
  /** Room beside the bar for the marker slots (#311 F4b). */
  const MARK = 12;
  // Same marks as a level shape (Primitive.svelte): gray dashed when missing,
  // amber with an arrow at the clipped end when out of range.
  const UNAVAILABLE = "#9ca3af",
    OUT_OF_RANGE = "#f59e0b";
  /** Where a marker points on the bar: 0 bottom/left .. 1 top/right. */
  function markerAt(level: FaceplateBar["level"]) {
    return level.state === "good"
      ? level.fraction
      : level.state === "high"
        ? 1
        : 0;
  }
  /** A triangle pointing at the bar from the marker room. */
  function markerPoints(f: number) {
    if (vertical) {
      const y = HEIGHT * (1 - f);
      return `${WIDTH + 1},${y} ${WIDTH + MARK - 1},${y - 5} ${WIDTH + MARK - 1},${y + 5}`;
    }
    const x = WIDTH * f;
    return `${x},${HEIGHT + 1} ${x - 5},${HEIGHT + MARK - 1} ${x + 5},${HEIGHT + MARK - 1}`;
  }
</script>

{#if bars.length}
  <div
    class="bars"
    class:horizontal={!vertical}
    role="group"
    aria-label={vertical ? "機器の計器の棒" : "機器の横の棒"}
  >
    {#each bars as bar (bar.name)}
      {@const level = bar.level}
      {@const marker =
        level.state === "unavailable" ? UNAVAILABLE : OUT_OF_RANGE}
      {@const room = bar.markers.length ? MARK : 0}
      <div
        class="bar"
        data-faceplate-bar={vertical ? bar.name : undefined}
        data-faceplate-hbar={vertical ? undefined : bar.name}
        data-level-state={level.state}
        data-level-simulated={level.simulated ? "" : undefined}
      >
        <div class="heading">{bar.heading}</div>
        <svg
          width={WIDTH + (vertical ? room : 0)}
          height={HEIGHT + (vertical ? 0 : room)}
          viewBox={`0 0 ${WIDTH + (vertical ? room : 0)} ${HEIGHT + (vertical ? 0 : room)}`}
          role="img"
          aria-label={`${bar.heading} · ${level.description}`}
          ><title>{bar.heading} · {level.description}</title>
          <rect class="track" width={WIDTH} height={HEIGHT} />
          {#if level.fraction !== undefined}
            <rect
              class="fill"
              data-level-fill
              {...levelFillRect(WIDTH, HEIGHT, direction, level.fraction)}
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
              {@const size = Math.min(WIDTH, HEIGHT) * 0.5}
              <polygon
                fill={marker}
                points={vertical
                  ? level.state === "high"
                    ? `${WIDTH / 2},0 ${WIDTH / 2 - size / 2},${size} ${WIDTH / 2 + size / 2},${size}`
                    : `${WIDTH / 2},${HEIGHT} ${WIDTH / 2 - size / 2},${HEIGHT - size} ${WIDTH / 2 + size / 2},${HEIGHT - size}`
                  : level.state === "high"
                    ? `${WIDTH},${HEIGHT / 2} ${WIDTH - size},${HEIGHT / 2 - size / 2} ${WIDTH - size},${HEIGHT / 2 + size / 2}`
                    : `0,${HEIGHT / 2} ${size},${HEIGHT / 2 - size / 2} ${size},${HEIGHT / 2 + size / 2}`}
              />{/if}
          {/if}
          {#each bar.markers as mark (mark.name)}
            <!-- 印（marker、#311 F4b）: Good は目盛の位置、範囲外は端、取得不能は破線の枠。 -->
            <g
              data-faceplate-marker={mark.name}
              data-marker-state={mark.level.state}
              ><title>{mark.heading} · {mark.level.description}</title>
              {#if mark.level.state === "unavailable"}
                <rect
                  class="marker-unavailable"
                  x={vertical ? WIDTH + 2.5 : 0.5}
                  y={vertical ? 0.5 : HEIGHT + 2.5}
                  width={vertical ? MARK - 4 : WIDTH - 1}
                  height={vertical ? HEIGHT - 1 : MARK - 4}
                  stroke-dasharray="4 3"
                />
              {:else}
                <polygon
                  class="marker"
                  class:out={mark.level.state !== "good"}
                  class:simulated={mark.level.simulated}
                  points={markerPoints(markerAt(mark.level))}
                />
              {/if}
            </g>
          {/each}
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
  .bars.horizontal {
    flex-direction: column;
    flex-wrap: nowrap;
  }
  .horizontal .bar {
    justify-items: start;
    max-width: none;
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
  .marker {
    fill: var(--banto-text);
  }
  .marker.out {
    fill: var(--banto-caution);
  }
  .marker.simulated {
    fill-opacity: 0.55;
  }
  .marker-unavailable {
    fill: none;
    stroke: var(--banto-text-muted);
    stroke-width: 1.5;
  }
</style>
