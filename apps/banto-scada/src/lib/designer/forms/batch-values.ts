/**
 * バッチ記録の「記録する値」の欄（S10b B4-1）。1 行に列の名前とタグを書く。256 行まで
 * あるので、表計算の 2 列をそのまま貼れるように、書き出しはタブ区切り。読むときは、
 * 名前の後のタブ・カンマ・空白で区切る。タグの外部名は前後の空白も名前の一部なので、
 * 削らない。この欄で書けない名前（タブ・改行を含む）は、別の名前に変えずに断る。
 */
export interface BatchValue {
  column: string;
  tag: string;
}

export const MAX_BATCH_VALUES = 256;
/** schema の `hubDbName` と同じ。 */
const HUB_NAME = /^[a-z][a-z0-9_]{0,62}$/;
const MAX_TAG = 1024;

export function hubName(value: string, label: string): string {
  if (!value) throw new Error(`${label}を入力してください`);
  if (!HUB_NAME.test(value))
    throw new Error(
      `${label}は、英小文字で始まる英小文字・数字・_ の 63 文字までにしてください: ${value}`,
    );
  return value;
}

export function batchValuesText(values: readonly BatchValue[]): string {
  return values.map(({ column, tag }) => `${column}\t${tag}`).join("\n");
}

/** `text` の末尾に 1 行足した文。名前とタグの確かめは {@link parseBatchValues} がする。 */
export function appendBatchValue(text: string, value: BatchValue): string {
  // 末尾の空行だけを除く。最後のタグの末尾の空白は名前の一部。
  const kept = text.trim() ? text.replace(/(?:\r?\n[^\S\r\n]*)+$/, "") : "";
  return `${kept}${kept ? "\n" : ""}${batchValuesText([value])}`;
}

/**
 * 編集した欄を読む。`before` は編集の前の値。書き換えていなければそのまま返す。改行を
 * 含むタグの名前は欄では 2 行に割れるので、その列の行が残っている間は断る。
 */
export function editedBatchValues(
  text: string,
  before: readonly BatchValue[],
): BatchValue[] {
  const lines = (value: string) => value.replace(/\r\n?/g, "\n");
  if (lines(text) === lines(batchValuesText(before))) return [...before];
  const values = parseBatchValues(text);
  const broken = before.find(
    ({ column, tag }) =>
      /[\r\n]/.test(tag) && values.some((value) => value.column === column),
  );
  if (broken)
    throw new Error(
      `列 ${broken.column} のタグの名前は改行を含むため、ここでは書けません。この行を消して適用してから、書き直してください`,
    );
  return values;
}

export function parseBatchValues(text: string): BatchValue[] {
  const values: BatchValue[] = [];
  const lines = new Map<string, number>();
  text.split(/\r?\n/).forEach((line, index) => {
    if (!line.trim()) return;
    const at = `記録する値の ${index + 1} 行目`;
    const parts = /^\s*([^\s,]+)(?:[^\S\t]*\t|\s*,\s*|\s+)(.*)$/s.exec(line);
    const tag = parts?.[2];
    if (!parts || !tag?.trim())
      throw new Error(`${at}に、列の名前とタグを並べて書いてください`);
    if (tag.includes("\t"))
      throw new Error(
        `${at}に、列の名前とタグのほかの値かタブがあります（タブを含むタグの名前は、ここでは書けません）`,
      );
    if ([...tag].length > MAX_TAG)
      throw new Error(`${at}のタグは ${MAX_TAG} 文字までにしてください`);
    const column = hubName(parts[1], `${at}の列の名前`);
    const before = lines.get(column);
    if (before !== undefined)
      throw new Error(`${at}の列は、${before} 行目と同じです: ${column}`);
    lines.set(column, index + 1);
    values.push({ column, tag });
  });
  if (!values.length) throw new Error("記録する値を 1 行以上書いてください");
  if (values.length > MAX_BATCH_VALUES)
    throw new Error(
      `記録する値は ${MAX_BATCH_VALUES} 行までです（今は ${values.length} 行）`,
    );
  return values;
}
