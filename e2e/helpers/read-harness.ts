import { expect, type Page } from "@playwright/test";

/**
 * Test-only read source (same as screen-state-color.spec.ts). The app is mounted
 * with a `readSource` whose delivery is exposed as `window.__readHarness.delivery`.
 * With `alarms`, the mock alarm feed of alarm-badge.spec.ts is mounted too
 * (`window.__bantoAlarmMock`).
 */
export async function fixtureEntry(page: Page, alarms = false) {
  await page.route("**/src/main.ts*", async (route) => {
    const response = await route.fetch();
    const original = await response.text();
    const mount =
      /if \("__TAURI_INTERNALS__" in window\) \{[\s\S]*?\} else \{\s*mount\(App,\s*\{\s*target:\s*document\.getElementById\("app"\)\s*\}\);\s*\}/;
    expect(original).toMatch(mount);
    const alarmFeed = alarms
      ? `const { createMockAlarmFeed } = await import("/src/lib/mock-alarm-feed.ts");
      const { feed, control } = createMockAlarmFeed();
      window.__bantoAlarmMock = control;`
      : "";
    const injected = `
      import { createSubscriber } from "/node_modules/.vite/deps/svelte_reactivity.js";
      const trackSource = createSubscriber(() => () => {});
      const h = window.__readHarness = {};
      const source = {subscribe(project, begin) {
        h.delivery = begin();
        return () => {};
      }};
      ${alarmFeed}
      mount(App, {target: document.getElementById("app"), props: {${alarms ? "alarmFeed: feed, " : ""}get readSource() {trackSource(); return source;}}});
    `;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}
