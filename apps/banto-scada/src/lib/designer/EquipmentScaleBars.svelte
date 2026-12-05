<script lang="ts">
  import { FACEPLATE_TICKS, type FaceplateBar } from "../faceplate-bars";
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
  const WIDTH = $derived(vertical ? 24 : 250),
    HEIGHT = $derived(vertical ? 140 : 14);
  /** Room beside the bar for the marker slots (#311 F4b). */
  const MARK = 12;
  /** Room for the scale ticks: left of a vertical bar, above a horizontal one. */
  const TICK = 7;
  /** Room at the bar's ends so a marker at an end is not cut off. */
  const PAD = 5;
  /** Minor ticks halve each division between the major ticks. */
  const MINOR = FACEPLATE_TICKS.slice(1).map(
    (f, i) => (f + FACEPLATE_TICKS[i]) / 2,
  );
  /** A tick line `length` long at `f` along the scale (in bar coordinates). */
  function tick(f: number, length: number) {
    return vertical
      ? { x1: -length - 1, x2: -1, y1: HEIGHT * (1 - f), y2: HEIGHT * (1 - f) }
      : { x1: WIDTH * f, x2: WIDTH * f, y1: -length - 1, y2: -1 };
  }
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
      {@const svgWidth = vertical ? TICK + WIDTH + room + 1 : WIDTH + 2 * PAD}
      {@const svgHeight = vertical ? HEIGHT + 2 * PAD : TICK + HEIGHT + room}
      <div
        class="bar"
        data-faceplate-bar={vertical ? bar.name : undefined}
        data-faceplate-hbar={vertical ? undefined : bar.name}
        data-level-state={level.state}
        data-level-simulated={level.simulated ? "" : undefined}
      >
        <div class="heading">{bar.heading}</div>
        <!-- 目盛の端の値（縦は上端に max、下端に min と単位。横は上に min・max と単位）。 -->
        {#if vertical}
          <div class="end" data-faceplate-scale-max>{bar.max}</div>
        {:else}
          <div
            class="ends"
            style:width={`${WIDTH}px`}
            style:margin-left={`${PAD}px`}
          >
            <span data-faceplate-scale-min>{bar.min}</span><span
              data-faceplate-scale-max
              >{bar.max}{#if bar.unit}{" "}<span class="unit">{bar.unit}</span
                >{/if}</span
            >
          </div>
        {/if}
        <svg
          width={svgWidth}
          height={svgHeight}
          viewBox={`0 0 ${svgWidth} ${svgHeight}`}
          role="img"
          aria-label={`${bar.heading} · ${level.description}`}
          ><title>{bar.heading} · {level.description}</title>
          <g
            transform={vertical
              ? `translate(${TICK},${PAD})`
              : `translate(${PAD},${TICK})`}
          >
            {#each FACEPLATE_TICKS as f (f)}<line
                class="tick"
                {...tick(f, 6)}
              />{/each}
            {#each MINOR as f (f)}<line
                class="tick minor"
                {...tick(f, 3)}
              />{/each}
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
            {#if !vertical && level.state === "good" && level.fraction !== undefined}
              <!-- 横の棒: 今の値の位置の小さい印（目盛の側）。 -->
              {@const x = WIDTH * Math.min(1, Math.max(0, level.fraction))}
              <polygon
                class="now"
                class:simulated={level.simulated}
                points={`${x},-1 ${x - 3},${-TICK + 1} ${x + 3},${-TICK + 1}`}
              />
            {/if}
          </g>
        </svg>
        {#if vertical}
          <div class="end" data-faceplate-scale-min>
            {bar.min}{#if bar.unit}{" "}<span class="unit">{bar.unit}</span
              >{/if}
          </div>
        {/if}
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
    justify-content: center;
    gap: 6px 14px;
    padding: 2px 0;
    font-size: 11px;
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
    gap: 1px;
    min-width: 56px;
    max-width: 96px;
  }
  .heading,
  .value,
  .end {
    text-align: center;
    overflow-wrap: anywhere;
  }
  .heading {
    font-size: 12px;
    font-weight: 600;
  }
  .end,
  .ends,
  .value {
    font-variant-numeric: tabular-nums;
    color: var(--banto-text-muted);
  }
  .ends {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }
  .value {
    font-size: 10px;
  }
  .unit {
    color: var(--banto-text-muted);
  }
  .tick {
    stroke: var(--banto-text-muted);
    stroke-width: 1;
  }
  .tick.minor {
    stroke-opacity: 0.6;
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
  .marker,
  .now {
    fill: var(--banto-text);
  }
  .marker.out {
    fill: var(--banto-caution);
  }
  .marker.simulated,
  .now.simulated {
    fill-opacity: 0.55;
  }
  .marker-unavailable {
    fill: none;
    stroke: var(--banto-text-muted);
    stroke-width: 1.5;
  }
</style>
