/**
 * 工程図の上の札の印と、画面の上の入力（#312）の押せなさ（equipment-tagout §7、
 * #315 T4b）。表示だけの判定を純関数に置く。書込みを止める判定は host が行う（§5）。
 * 札の写しは Runtime の上端（T4a）か Editor の模擬の札の 1 つを使い、ここでは
 * 購読しない。当て方は同じ Project の機器の id（T3a）。
 */
import {
  equipmentTagView,
  tagPlacedByText,
  tagBlockText,
  type EquipmentTag,
  type EquipmentTagView,
  type TagoutSnapshot,
} from "./tagout";
import type { BatchPlan } from "./operation-batch";

/** 描画へ渡す札の写し（表示プレビュー・運転表示・Runtime だけ）。 */
export interface TagoutDisplay {
  snapshot: TagoutSnapshot;
  /** 表示中の Project（札はこの Project の機器の id で当てる）。 */
  projectId: string;
}

/** 工程図の上の札の印。 */
export interface DiagramTagMark {
  tagId: string;
  /** `aria-label`（「札: 掛けた人・理由」。小窓の札の印と同じ文）。 */
  label: string;
  /** 掛けた人・時刻・理由の最初の行（`<title>`）。 */
  title: string;
}

/** 札の印の `aria-label`（小窓の札の欄 T3b と同じ）。 */
export function tagMarkLabel(tag: EquipmentTag): string {
  return `札: ${tagPlacedByText(tag)}・${tag.reason.split(/\r?\n/, 1)[0]}`;
}

/**
 * 機器の札の印。札が掛かっているときだけ出す（照合待ち・読めないときも、一覧に
 * 札があれば出す）。札を確かめられないことは上端（Runtime）と押下の理由で示し、
 * 札の無い機器に印を出さない。写しが無ければ出さない。
 */
export function diagramTagMark(
  display: TagoutDisplay | undefined,
  equipmentId: string | undefined,
): DiagramTagMark | null {
  if (!display || !equipmentId) return null;
  const view = equipmentTagView(
    display.snapshot,
    display.projectId,
    equipmentId,
  );
  if (view.kind !== "tagged") return null;
  return {
    tagId: view.tag.id,
    label: tagMarkLabel(view.tag),
    title: `操作禁止の札（${tagPlacedByText(view.tag)}・${view.tag.reason.split(/\r?\n/, 1)[0]}）`,
  };
}

/** 画面の上の入力の機器の札の見え方。写しが無ければ null（札で止めない）。 */
export function pressTagView(
  display: TagoutDisplay | undefined,
  equipmentId: string,
): EquipmentTagView | null {
  return display
    ? equipmentTagView(display.snapshot, display.projectId, equipmentId)
    : null;
}

/**
 * 画面の上の入力を札で押せないときの理由（小窓の操作の行 T3b と同じ文）。
 * 札を確かめられない・確かめている途中も押せない（T3a/T3b の規則）。
 */
export function pressTagBlock(
  display: TagoutDisplay | undefined,
  equipmentId: string,
): string | null {
  const view = pressTagView(display, equipmentId);
  return view ? tagBlockText(view) : null;
}

/**
 * 押せない理由を札と合わせる。札があれば札の文を先に出し（ほかの理由より
 * 優先）、無ければ今までの理由、その次に札を確かめられない理由（T3b と同じ順）。
 */
export function withTagBlock(
  view: EquipmentTagView | null,
  other: string | null,
): string | null {
  const tag = view ? tagBlockText(view) : null;
  return view?.kind === "tagged" ? tag : (other ?? tag);
}

/**
 * 選んで一括の計画から、札の機器の行（札を確かめられない行を含む）を書けない
 * 行にして要求から外す。理由の文は `tagTexts`（行の番号 → 文）。
 */
export function batchPlanWithTags(
  plan: BatchPlan,
  block: (equipmentId: string) => string | null,
): { plan: BatchPlan; tagTexts: ReadonlyMap<number, string> } {
  const tagTexts = new Map<number, string>();
  if (!plan.ok) return { plan, tagTexts };
  const rows = plan.rows.map((row) => {
    if (row.blocked || !row.equipmentId) return row;
    const text = block(row.equipmentId);
    if (text === null) return row;
    tagTexts.set(row.row, text);
    return { ...row, blocked: "tagged_out" as const };
  });
  if (tagTexts.size === 0) return { plan, tagTexts };
  const sent = plan.request
    ? plan.request.rows.filter((row) => !tagTexts.has(row.row))
    : [];
  return {
    plan: {
      ...plan,
      rows,
      request:
        plan.request && sent.length ? { ...plan.request, rows: sent } : null,
    },
    tagTexts,
  };
}
