// 画面のひな形の展開（#536、docs/design/editor/screen-template.md）。
//
// 保存した Project は、ひな形の画面（`template` の欄を持つ画面）と表の行を持つ。
// 展開は、ひな形の画面を行ごとの普通の画面に置き換えた Project を作る。表示・読取り・
// 画面切替は展開後を使う。Rust の `screen_template.rs` と同じ結果・同じ文言にする
// （共通の契約: `examples/screen-template-cases.json`・`screen-template.expanded.json`）。
import { imageAssetReferences } from "./asset-references";
import type {
  Project,
  ProjectLocale,
  Screen,
  ScreenObject,
  SymbolTextValue,
} from "./project";

export interface ScreenTemplateInstance {
  /** ページ（展開後の画面）の id。 */
  id: string;
  values: Record<string, string>;
  valueTranslations?: Partial<Record<ProjectLocale, Record<string, string>>>;
  /** ひな形に置いた機器の id → この行の機器の id。 */
  equipment?: Record<string, string>;
  /** このページに出さない部品（ひな形に置いた部品の id）。 */
  hiddenObjectIds?: string[];
}
export interface ScreenTemplate {
  parameters: { name: string }[];
  instances: ScreenTemplateInstance[];
  /** 全ページで同じ機器を指す、と明示した機器の id。 */
  sharedEquipment?: string[];
}

/** 展開後の画面の出どころ（ひな形の名前と、何行目か）。 */
export interface TemplateOrigin {
  title: string;
  row: number;
}
export interface TemplateExpansion {
  /** ひな形の画面を行ごとの画面に置き換えた Project。 */
  runtime: Project;
  /** `runtime` に、`template` の欄を外したひな形の画面を足したもの（検査用）。 */
  check: Project;
  /** `runtime` の画面ごとの出どころ。普通の画面は `null`。 */
  origins: (TemplateOrigin | null)[];
}

// SHA-256（同期）。WebCrypto は非同期で、読込みの検査の中では使えない。
const K = new Uint32Array(64);
{
  let count = 0;
  for (let candidate = 2; count < 64; candidate++) {
    let prime = true;
    for (let divisor = 2; divisor * divisor <= candidate; divisor++)
      if (candidate % divisor === 0) {
        prime = false;
        break;
      }
    if (prime) K[count++] = (Math.cbrt(candidate) % 1) * 2 ** 32;
  }
}
function sha256Ascii(text: string): Uint8Array {
  const length = text.length;
  const padded = new Uint8Array((((length + 8) >> 6) + 1) << 6);
  for (let i = 0; i < length; i++) padded[i] = text.charCodeAt(i);
  padded[length] = 0x80;
  const view = new DataView(padded.buffer);
  view.setUint32(padded.length - 4, length * 8);
  const h = new Uint32Array([
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
    0x1f83d9ab, 0x5be0cd19,
  ]);
  const w = new Uint32Array(64);
  const rotate = (value: number, by: number) =>
    (value >>> by) | (value << (32 - by));
  for (let offset = 0; offset < padded.length; offset += 64) {
    for (let i = 0; i < 16; i++) w[i] = view.getUint32(offset + i * 4);
    for (let i = 16; i < 64; i++) {
      const s0 =
        rotate(w[i - 15], 7) ^ rotate(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      const s1 =
        rotate(w[i - 2], 17) ^ rotate(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }
    let [a, b, c, d, e, f, g, hh] = h;
    for (let i = 0; i < 64; i++) {
      const s1 = rotate(e, 6) ^ rotate(e, 11) ^ rotate(e, 25);
      const t1 = (hh + s1 + ((e & f) ^ (~e & g)) + K[i] + w[i]) | 0;
      const s0 = rotate(a, 2) ^ rotate(a, 13) ^ rotate(a, 22);
      const t2 = (s0 + ((a & b) ^ (a & c) ^ (b & c))) | 0;
      hh = g;
      g = f;
      f = e;
      e = (d + t1) | 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) | 0;
    }
    h[0] += a;
    h[1] += b;
    h[2] += c;
    h[3] += d;
    h[4] += e;
    h[5] += f;
    h[6] += g;
    h[7] += hh;
  }
  const out = new Uint8Array(32);
  const result = new DataView(out.buffer);
  h.forEach((word, i) => result.setUint32(i * 4, word));
  return out;
}

/**
 * 行の id と元の id から、展開後の id を決める。2 つの id をつないだ ASCII の
 * SHA-256 の先頭 16 バイトを、UUIDv7 の形（版 7・variant 10）にする。
 */
export function deriveTemplateId(rowId: string, id: string): string {
  const bytes = sha256Ascii(rowId + id).slice(0, 16);
  bytes[6] = (bytes[6] & 0x0f) | 0x70;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join(
    "",
  );
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

/** ページの id を行の id にし、画面の中の id と、それを指す項目を付け替える。 */
function renewIds(page: Screen, rowId: string): void {
  const renew = (id: string) => deriveTemplateId(rowId, id);
  page.id = rowId;
  if (page.conveyor)
    page.conveyor = { ...page.conveyor, id: renew(page.conveyor.id) };
  for (const folder of page.folders) {
    folder.id = renew(folder.id);
    if (folder.parentId) folder.parentId = renew(folder.parentId);
  }
  for (const group of page.groups) {
    group.id = renew(group.id);
    group.memberIds = group.memberIds.map(renew);
  }
  for (const object of page.objects) {
    object.id = renew(object.id);
    if (object.folderId) object.folderId = renew(object.folderId);
    const shape = object.shape;
    if ("stateColor" in shape && shape.stateColor)
      shape.stateColor.textId = renew(shape.stateColor.textId);
    if (shape.type === "polyline" && shape.connections)
      for (const end of Object.values(shape.connections))
        if (end) end.targetObjectId = renew(end.targetObjectId);
  }
}

/** `{名前}` の値。無い名前は `undefined`。`locale` は訳の言語（原文は無し）。 */
type Lookup = (name: string, locale?: string) => string | undefined;

const UNBALANCED =
  "{ と } の対応を確かめてください（文字としては {{ と }} と書きます）";

/**
 * 1 つの文字列の `{名前}` を置き換える。`{{`・`}}` は文字としての `{`・`}`
 * （`literal` で、出すものを替えられる）。
 */
export function substituteTemplateText(
  text: string,
  lookup: Lookup,
  locale?: string,
  literal: (brace: string) => string = (brace) => brace,
): string {
  if (!/[{}]/u.test(text)) return text;
  let out = "";
  let rest = text;
  for (;;) {
    const at = rest.search(/[{}]/u);
    if (at < 0) break;
    out += rest.slice(0, at);
    const brace = rest[at];
    rest = rest.slice(at + 1);
    if (rest.startsWith(brace)) {
      out += literal(brace);
      rest = rest.slice(1);
      continue;
    }
    if (brace === "}") throw new Error(UNBALANCED);
    const end = rest.search(/[{}]/u);
    if (end < 0 || rest[end] === "{") throw new Error(UNBALANCED);
    const name = rest.slice(0, end);
    const value = lookup(name, locale);
    if (value === undefined)
      throw new Error(`引数「${name}」は宣言にありません`);
    out += value;
    rest = rest.slice(end + 1);
  }
  return out + rest;
}

interface Bound {
  binding?: { externalName: string };
}
interface Translated {
  text?: string;
  textTranslations?: Partial<Record<string, string>>;
}

/**
 * ひな形の画面の、引数を書ける場所すべてを `rewrite` で書き換える（`locale` は訳の
 * 言語。原文とタグ名は無し）。エラーには場所を添える。
 */
export function rewriteTemplateTexts(
  screen: Screen,
  title: string,
  rewrite: (text: string, locale?: string) => string,
): void {
  const at = (part: string, run: () => void) => {
    try {
      run();
    } catch (error) {
      throw new Error(
        `ひな形「${title}」の${part}: ${(error as Error).message}`,
      );
    }
  };
  const translations = (map: Partial<Record<string, string>> | undefined) => {
    if (!map) return;
    for (const locale of Object.keys(map))
      map[locale] = rewrite(map[locale]!, locale);
  };
  const binding = (owner: Bound) => {
    if (owner.binding)
      owner.binding = {
        ...owner.binding,
        externalName: rewrite(owner.binding.externalName),
      };
  };
  const text = (owner: Translated) => {
    if (typeof owner.text === "string") owner.text = rewrite(owner.text);
    translations(owner.textTranslations);
  };
  at("画面名", () => {
    screen.name = rewrite(screen.name);
    translations(screen.nameTranslations);
  });
  for (const object of screen.objects)
    at(`部品「${object.name ?? object.id}」`, () => {
      const shape = object.shape as ScreenObject["shape"] & Bound;
      binding(shape);
      if (shape.type === "text") text(shape as Translated);
      else if (shape.type === "symbol")
        // 配置ごとの文言（#345）。
        for (const value of Object.values(shape.textValues ?? {})) text(value);
      else if (shape.type === "navButton") shape.label = rewrite(shape.label);
      else if (shape.type === "eventList") {
        // 警報の一覧の見出し。空になったら既定の見出しを出す。
        if (shape.title) text(shape.title);
      } else if (shape.type === "table")
        for (const row of shape.cells)
          for (const cell of row) {
            if (typeof cell.text === "string") cell.text = rewrite(cell.text);
            binding(cell as Bound);
          }
      // 図形の中の文字（面の図形の `label` はオブジェクト。画面切替ボタンの `label`
      // は文字列で、上で済んでいる）。
      const label = (shape as { label?: unknown }).label;
      if (label && typeof label === "object") {
        text(label as Translated);
        binding(label as Bound);
      }
    });
}

/** ひな形の画面の、置き換える場所すべてに引数の値を当てる。 */
function substituteScreen(screen: Screen, title: string, lookup: Lookup): void {
  rewriteTemplateTexts(screen, title, (text, locale) =>
    substituteTemplateText(text, lookup, locale),
  );
  for (const { shape } of screen.objects)
    if (shape.type === "symbol")
      for (const value of Object.values(shape.textValues ?? {}))
        dropBlankTranslations(value);
    else if (shape.type === "eventList" && shape.title)
      dropBlankTranslations(shape.title);
}

/**
 * 置き換えた後の、配置ごとの文言 1 つを保存の決まりに合わせる。空になった原文は
 * 「文字を出さない」なので訳も外し、空になった訳はその言語だけ外して原文を出す。
 * Rust の `drop_blank_translations` と同じ。
 */
function dropBlankTranslations(value: SymbolTextValue): void {
  const map = value.textTranslations;
  if (!map) return;
  for (const locale of Object.keys(map) as ProjectLocale[])
    // 空白の範囲は schema の訳の決まり（`shapeTextTranslations`）と同じ。
    if (!value.text || !/[^\s\u0085]/u.test(map[locale]!)) delete map[locale];
  if (!Object.keys(map).length) delete value.textTranslations;
}

/** 行の値を引く。訳は、無い名前だけ元の値を使う。 */
export function templateRowLookup(row: ScreenTemplateInstance): Lookup {
  return (name, locale) => {
    const translated =
      locale === undefined
        ? undefined
        : row.valueTranslations?.[locale as ProjectLocale];
    if (translated && Object.hasOwn(translated, name)) return translated[name];
    return Object.hasOwn(row.values, name) ? row.values[name] : undefined;
  };
}

/**
 * Designer のキャンバスに出す、行の値を当てたひな形の画面。編集の操作がひな形に
 * 届くように、画面と部品の id はひな形のまま（展開したページの id にはしない）。
 */
export function templateRowScreen(
  screen: Screen,
  row: ScreenTemplateInstance,
  mode: "edit" | "preview" = "edit",
): Screen {
  const shown = structuredClone(screen);
  delete shown.template;
  // 隠した部品は、プレビューでは運転表示のページと同じく取り除く。編集では、選択と
  // 部品どうしの参照を保つため、見えなくするだけにする。
  const hidden = new Set(row.hiddenObjectIds);
  if (mode === "preview") {
    hideObjects(shown, row);
    const rows = screen.template?.instances ?? [];
    const index = rows.findIndex(({ id }) => id === row.id);
    resolvePageSteps(shown, rows[index - 1]?.id, rows[index + 1]?.id);
  } else
    for (const object of shown.objects)
      if (hidden.has(object.id)) object.visible = false;
  // 共通の機器と、対応の無い機器はそのまま（対応の漏れは Project の検査が拒否する）。
  const shared = new Set(screen.template?.sharedEquipment);
  const targets = new Map(Object.entries(row.equipment ?? {}));
  visitEquipment(shown.objects, (id) =>
    shared.has(id) ? undefined : targets.get(id),
  );
  substituteScreen(shown, screen.name, templateRowLookup(row));
  return shown;
}

/**
 * 行の機器を選ぶ編集の検査（#669 レビュー）。展開の検査は画面で使う機器の対応だけを
 * 見るが、新しく選ぶときは、まだ部品を置いていない機器の重なり・共通との衝突も断る。
 */
export function checkTemplateEquipment(project: Project, screen: Screen): void {
  const rows = screen.template?.instances ?? [];
  const check = equipmentRows(
    project,
    screen,
    rows.flatMap((row) => Object.keys(row.equipment ?? {})),
  );
  rows.forEach((row, index) =>
    within(`${index + 1} 行目`, () => check(row, index + 1)),
  );
}

/** エラーに場所を添える。 */
function within<T>(place: string, run: () => T): T {
  try {
    return run();
  } catch (error) {
    throw new Error(`${place}: ${(error as Error).message}`);
  }
}

/**
 * 画面の一覧（`pageList`）に並べたひな形の画面を、その場所で、表の並びの行のページに
 * 替える。先に並んでいるページは繰り返さない。並べたひな形が無ければ同じ画面を返す。
 */
export function resolvePageLists(
  screen: Screen,
  screens: readonly Screen[],
): Screen {
  const pagesOf = new Map(
    screens.flatMap(({ id, template }) =>
      template ? [[id, template.instances.map((row) => row.id)] as const] : [],
    ),
  );
  const listed = ({ shape }: ScreenObject) =>
    shape.type === "pageList" && shape.screenIds.some((id) => pagesOf.has(id));
  if (!screen.objects.some(listed)) return screen;
  return {
    ...screen,
    objects: screen.objects.map((object) => {
      if (object.shape.type !== "pageList" || !listed(object)) return object;
      const screenIds = [
        ...new Set(
          object.shape.screenIds.flatMap((id) => pagesOf.get(id) ?? [id]),
        ),
      ];
      return {
        ...object,
        shape: { ...object.shape, screenIds },
      } as ScreenObject;
    }),
  };
}

/**
 * 画面切替ボタンの行き先「次のページ」「前のページ」を、表の隣の行のページに替える。
 * 隣の行が無ければ行き先を外す（押せないボタンになる）。
 */
function resolvePageSteps(
  page: Screen,
  previous: string | undefined,
  next: string | undefined,
): void {
  for (const { shape } of page.objects) {
    if (shape.type !== "navButton") continue;
    const kind = shape.target?.kind;
    if (kind !== "nextPage" && kind !== "previousPage") continue;
    const screenId = kind === "nextPage" ? next : previous;
    if (screenId) shape.target = { kind: "screen", screenId };
    else delete shape.target;
  }
}

/**
 * 行の `hiddenObjectIds` の部品を、ページから取り除く。隠した部品はタグを読まず、
 * 機器の対応も要らない。グループからは外し（残りが 1 つならグループも無くす）、
 * 隠した部品への配管の接続は外す（端点の位置は保存した値のまま）。
 */
function hideObjects(page: Screen, row: ScreenTemplateInstance): void {
  const hidden = new Set(row.hiddenObjectIds);
  if (!hidden.size) return;
  const objects = page.objects.filter((object) => !hidden.has(object.id));
  if (page.objects.length - objects.length !== hidden.size)
    throw new Error("隠す部品がひな形に見つかりません");
  for (const { id, name, shape } of objects) {
    if (
      "stateColor" in shape &&
      shape.stateColor &&
      hidden.has(shape.stateColor.textId)
    )
      throw new Error(
        `部品「${name ?? id}」の色が、隠す部品に従っています。一緒に隠すか、色の設定を変えてください`,
      );
    if (shape.type !== "polyline" || !shape.connections) continue;
    const ends = Object.entries(shape.connections).filter(
      ([, end]) => end && !hidden.has(end.targetObjectId),
    );
    if (ends.length) shape.connections = Object.fromEntries(ends);
    else delete shape.connections;
  }
  page.objects = objects;
  for (const group of page.groups)
    group.memberIds = group.memberIds.filter((id) => !hidden.has(id));
  page.groups = page.groups.filter((group) => group.memberIds.length > 1);
}

/** 消した部品の id を、行の隠す部品から外す（編集の仕上げ）。 */
export function pruneHiddenObjects(project: Project): void {
  for (const screen of project.screens) {
    if (!screen.template) continue;
    const ids = new Set(screen.objects.map((object) => object.id));
    for (const row of screen.template.instances) {
      if (!row.hiddenObjectIds) continue;
      row.hiddenObjectIds = row.hiddenObjectIds.filter((id) => ids.has(id));
      if (!row.hiddenObjectIds.length) delete row.hiddenObjectIds;
    }
  }
}

/** 展開後の画面の上限（schema の `screens` の `maxItems`）。 */
const MAX_SCREENS = 100;

/**
 * 機器を指す項目（Symbol 配置の `equipmentId`、表のセルの `equipmentSlot`）を順に見て、
 * `replace` が返す id に替える（`undefined` ならそのまま）。
 */
function visitEquipment(
  value: unknown,
  replace: (id: string) => string | undefined,
): void {
  if (!value || typeof value !== "object") return;
  const owner = value as Record<string, unknown>;
  for (const [key, item] of Object.entries(owner))
    if (key === "equipmentId" && typeof item === "string") {
      const next = replace(item);
      if (next !== undefined) owner[key] = next;
    } else visitEquipment(item, replace);
}

/** 画面に置いた部品が指す機器の id（重複なし）。 */
export function screenEquipmentIds(screen: Pick<Screen, "objects">): string[] {
  const used = new Set<string>();
  visitEquipment(screen.objects, (id) => {
    used.add(id);
    return undefined;
  });
  return [...used];
}

/**
 * ひな形に置いた機器の、行ごとの置き換え先の検査（書込みの境界）。画面で使う機器は、
 * すべての行が別々の機器へ対応させる「ページごとの機器」か、`sharedEquipment` に明示
 * した「全ページで共通の機器」のどちらかにする。返すのは、行の対応を確かめて置き換え
 * 先を返す関数（行の順に呼ぶ）。画面で使っていない機器（この行で隠した部品だけが使う
 * 機器を含む）の対応は、台帳にあることだけを確かめて、展開には使わない。
 */
function equipmentRows(
  saved: Project,
  screen: Screen,
  /**
   * 画面に置いていなくても確かめる機器（対応の無い行は許す）。置いてあって、行で
   * 隠した部品だけが使う機器は、その行では確かめない（出すときに展開が確かめる）。
   */
  unused: readonly string[] = [],
) {
  const ledger = new Map(
    (saved.equipment ?? []).map((item) => [item.id, item]),
  );
  const shared = new Set(screen.template?.sharedEquipment);
  if ([...shared].some((id) => !ledger.has(id)))
    throw new Error("共通の機器が台帳に見つかりません");
  const paged = screenEquipmentIds(screen).filter((id) => !shared.has(id));
  if (paged.some((id) => !ledger.has(id)))
    throw new Error("関連付けた機器が見つかりません");
  /** これまでの行が使った機器 → その行の番号。 */
  const taken = new Map<string, number>();
  return (row: ScreenTemplateInstance, number: number) => {
    const given = new Map(Object.entries(row.equipment ?? {}));
    for (const from of [...given.keys()].sort()) {
      const source = ledger.get(from);
      if (!source || !ledger.has(given.get(from)!))
        throw new Error("対応の機器が台帳に見つかりません");
      if (shared.has(from))
        throw new Error(
          `共通の機器「${source.code}」には、行ごとの機器を指定できません`,
        );
    }
    const targets = new Map<string, string>();
    const hidden = new Set(row.hiddenObjectIds);
    const shown = new Set(
      hidden.size
        ? screenEquipmentIds({
            objects: screen.objects.filter((object) => !hidden.has(object.id)),
          })
        : paged,
    );
    const needed = paged.filter((id) => shown.has(id));
    const unplaced = unused.filter((id) => !paged.includes(id));
    for (const from of new Set([...needed, ...unplaced])) {
      const source = ledger.get(from)!;
      const to = given.get(from);
      if (to === undefined && !needed.includes(from)) continue;
      if (to === undefined)
        throw new Error(
          `機器「${source.code}」に対応する機器がありません。ひな形の表で、行ごとの機器か全ページで共通かを選んでください`,
        );
      const target = ledger.get(to)!;
      if (target.typeId !== source.typeId)
        throw new Error(
          `機器「${source.code}」に、種別の違う機器「${target.code}」が対応しています`,
        );
      if (shared.has(to))
        throw new Error(
          `機器「${target.code}」は共通の機器なので、行ごとの機器にできません`,
        );
      const other = taken.get(to);
      if (other !== undefined)
        throw new Error(
          other === number
            ? `機器「${target.code}」が 1 つの行で重複しています`
            : `機器「${target.code}」は ${other} 行目でも使っています`,
        );
      taken.set(to, number);
      targets.set(from, to);
    }
    return targets;
  };
}

/** 画面を指す項目が、ひな形の画面を指しているか。 */
function refersTo(value: unknown, templateIds: ReadonlySet<string>): boolean {
  if (Array.isArray(value))
    return value.some((item) => refersTo(item, templateIds));
  if (!value || typeof value !== "object") return false;
  return Object.entries(value).some(
    ([key, item]) =>
      ((key === "screenId" ||
        key === "startScreenId" ||
        key === "headerScreenId" ||
        key === "footerScreenId") &&
        typeof item === "string" &&
        templateIds.has(item)) ||
      refersTo(item, templateIds),
  );
}

/**
 * 保存した形の Project を展開する。ひな形が 1 つも無いときは `null`（保存した形を
 * そのまま使う）。schema の検査を通った Project を渡す。
 */
export function expandScreenTemplates(
  saved: Project,
): TemplateExpansion | null {
  if (saved.screens.every((screen) => !screen.template)) return null;
  // 展開後の画面の枚数は、行を複製する前に数える。
  const pages = saved.screens.reduce(
    (count, screen) => count + (screen.template?.instances.length ?? 1),
    0,
  );
  if (pages > MAX_SCREENS)
    throw new Error(
      `ひな形の行を展開すると画面が ${pages} 枚になります。${MAX_SCREENS} 枚までにしてください`,
    );
  const runtime: Screen[] = [];
  const check: Screen[] = [];
  const origins: (TemplateOrigin | null)[] = [];
  const templateIds = new Set<string>();
  for (const screen of saved.screens) {
    const template = screen.template;
    if (!template) {
      const page = resolvePageLists(screen, saved.screens);
      runtime.push(page);
      check.push(page);
      origins.push(null);
      continue;
    }
    const title = screen.name;
    templateIds.add(screen.id);
    const names = new Set<string>();
    for (const { name } of template.parameters) {
      if (names.has(name))
        throw new Error(
          `ひな形「${title}」: 引数の名前「${name}」が重複しています`,
        );
      names.add(name);
    }
    const equipmentOf = within(`ひな形「${title}」`, () =>
      equipmentRows(saved, screen),
    );
    const plain = structuredClone(resolvePageLists(screen, saved.screens));
    delete plain.template;
    const source = structuredClone(plain);
    // ひな形そのものには次・前のページが無い。
    resolvePageSteps(plain, undefined, undefined);
    // 行が無くても、ひな形の中の書き方は確かめる。
    substituteScreen(structuredClone(plain), title, (name) =>
      names.has(name) ? "" : undefined,
    );
    template.instances.forEach((row, index) => {
      const number = index + 1;
      const keys = Object.keys(row.values);
      const declared =
        keys.length === names.size &&
        keys.every((name) => names.has(name)) &&
        Object.values(row.valueTranslations ?? {}).every((map) =>
          Object.keys(map ?? {}).every((name) => names.has(name)),
        );
      if (!declared)
        throw new Error(
          `ひな形「${title}」の ${number} 行目: 引数の値が宣言と合いません`,
        );
      const page = structuredClone(source);
      resolvePageSteps(
        page,
        template.instances[index - 1]?.id,
        template.instances[index + 1]?.id,
      );
      const targets = within(`ひな形「${title}」の ${number} 行目`, () => {
        hideObjects(page, row);
        return equipmentOf(row, number);
      });
      renewIds(page, row.id);
      visitEquipment(page.objects, (id) => targets.get(id));
      substituteScreen(page, title, templateRowLookup(row));
      runtime.push(page);
      check.push(page);
      origins.push({ title, row: number });
    });
    check.push(plain);
  }
  if (!runtime.length)
    throw new Error("表示する画面がありません。ひな形に行を足してください");
  const expanded: Project = { ...saved, screens: runtime };
  // 行が 0 件のひな形だけが使う画像は、展開後には使用先が無い。展開後の Project も
  // 普通の Project として読める（未使用の画像資産宣言が無い）ように、宣言から外す。
  const used = new Set(
    imageAssetReferences(expanded).map((reference) => reference.assetId),
  );
  if (saved.assets.some((asset) => !used.has(asset.id)))
    expanded.assets = saved.assets.filter((asset) => used.has(asset.id));
  if (refersTo(expanded, templateIds))
    throw new Error(
      "ひな形の画面は、行き先・埋め込み・運転表示の枠に指定できません。行のページを指定してください",
    );
  return { runtime: expanded, check: { ...saved, screens: check }, origins };
}

/** 展開後の schema の検査のエラーに、どのひな形の何行目かを添える。 */
export function locateTemplateError(
  origins: readonly (TemplateOrigin | null)[],
  path: string,
  message: string,
): string {
  const index = /^\/screens\/(\d+)(?:\/|$)/u.exec(path)?.[1];
  const origin = index === undefined ? null : origins[Number(index)];
  return origin
    ? `ひな形「${origin.title}」の ${origin.row} 行目の展開後: ${path} ${message}`
    : `ひな形の展開後: ${path} ${message}`;
}

/**
 * 表示・読取りに使う Project。ひな形の画面を行ごとの画面に置き換える。ひな形が
 * 無ければ同じ Project をそのまま返す。検査を通った Project を渡す。
 */
export function expandProject(project: Project): Project {
  return expandScreenTemplates(project)?.runtime ?? project;
}

/**
 * 画面の参照（行き先・埋め込み）を調べるための Project。行ごとのページと、`template`
 * の欄を外したひな形の画面の両方を持つ。ひな形が無ければ同じ Project。
 */
export function templateReferenceProject(project: Project): Project {
  return expandScreenTemplates(project)?.check ?? project;
}

/** 行のページの id から、その行を持つひな形の画面を引く。 */
export function templateOfPage(
  screens: readonly Screen[],
  pageId: string,
): Screen | undefined {
  return screens.find((screen) =>
    screen.template?.instances.some((row) => row.id === pageId),
  );
}

/** 行き先に指定できる画面（普通の画面か、ひな形の行のページ）があるか。 */
export function hasPage(screens: readonly Screen[], id: string): boolean {
  return (
    screens.some((screen) => screen.id === id && !screen.template) ||
    !!templateOfPage(screens, id)
  );
}
