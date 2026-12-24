import { expect, type Page } from "@playwright/test";
import fixture from "../../examples/catalog-view.json" with { type: "json" };

/** 試験から候補を渡せる Host catalog を付けて App を起動する。 */
export async function entry(page: Page) {
  await page.route("**/src/main.ts*", async (route) => {
    const response = await route.fetch();
    const original = await response.text();
    const mount =
      /mount\(App,\s*\{\s*target:\s*document\.getElementById\("app"\)\s*\}\);/;
    expect(original).toMatch(mount);
    const injected = `
      const { createSubscriber } = await import("/node_modules/.vite/deps/svelte_reactivity.js");
      let notify = () => {};
      const track = createSubscriber(update => {notify = update; return () => {};});
      const h = window.__catalogHarness = { throwSubscribe: false, throwUnsubscribe: false };
      const makeSource = () => ({subscribe(project, begin) {
        h.project = project; h.begin = begin; h.delivery = begin();
        if (h.throwSubscribe) throw Error("test subscribe failure");
        return () => {if(h.throwUnsubscribe) throw Error("test cleanup failure");};
      }});
      let source = makeSource();
      h.replace = () => {h.previous = h.delivery; h.previousBegin = h.begin; source = makeSource(); notify();};
      h.restart = () => {h.previous = h.delivery; h.delivery = h.begin();};
      mount(App, {target: document.getElementById("app"), props: {get catalogSource() {track(); return source;}}});
    `;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}
/** 今の Project の候補として `view` を渡す。 */
export async function publish(page: Page, view: object = fixture.view) {
  return page.evaluate(
    (view: any) => {
      const h = (window as any).__catalogHarness;
      view.projectId = h.project.manifest.projectId;
      view.projectRevision = h.project.manifest.projectRevision;
      return h.delivery.receive(view);
    },
    structuredClone(view) as any,
  );
}
