// The folder of one run. Always a new one: nothing that is there is deleted or
// written over, whatever `BATCH_WORK` names and however many runs there are.
import { mkdirSync } from "node:fs";
import { join } from "node:path";

/** Makes `<work>/<name>-<when>-<process id>`; an error if it is there. */
export function newFolder(work, name, now = new Date(), id = process.pid) {
  const when = now.toISOString().replace(/[-:]|\..*/g, "");
  const dir = join(work, `${name}-${when}-${id}`);
  mkdirSync(work, { recursive: true });
  mkdirSync(dir);
  return dir;
}
