/**
 * Runtime の上端の「札 n」と札の一覧の窓（equipment-tagout §7、#315 T4a）。
 * 表示だけの判定を純関数に置く。書込みを止める判定は host が行う（§5）。
 */
import type { DisplayLocale } from "./localization.svelte";
import * as m from "./paraglide/messages.js";
import {
  formatTagTime,
  tagPlacedByText,
  tagoutErrorText,
  tagoutStateText,
  type EquipmentTag,
  type TagoutSnapshot,
} from "./tagout";

export interface TagEntryBadge {
  variant: "neutral" | "warning" | "danger";
  label: string;
  title: string;
  /** 札の数を確かめられたか（確かめられなければ件数を出さない）。 */
  known: boolean;
}

/** 札の状態を信じてよくないときの理由（届かない・照合待ち・読めない）。 */
export function tagoutUnknownReason(snapshot: TagoutSnapshot): string | null {
  if (snapshot.kind === "loading") return null;
  if (snapshot.kind === "failed") return tagoutErrorText(snapshot.error);
  return snapshot.list.tagout.state === "ready"
    ? null
    : tagoutStateText(snapshot.list.tagout);
}

/**
 * 上端の札。0 件のときも出す。server に届かない・一覧を読めない・照合待ち・
 * 知らせを受けられないときは「札: 確かめられません」で、件数を出さない。
 * 知らせの登録が済むまで（`tracking: false`）・知らせの後の読み直しの間
 * （`rereading`、#494 オーナー）は確かめている途中とする。
 */
export function tagEntryBadge(
  snapshot: TagoutSnapshot,
  locale: DisplayLocale = "ja",
): TagEntryBadge {
  const say = { locale };
  const unknown = tagoutUnknownReason(snapshot);
  if (unknown !== null)
    return {
      variant: "danger",
      label: m.tags_unknown({}, say),
      // The reason is in Japanese only: the English text leaves it to the list.
      title: m.tags_unknown_title({ reason: unknown }, say),
      known: false,
    };
  if (snapshot.kind !== "loaded" || !snapshot.tracking || snapshot.rereading)
    return {
      variant: "neutral",
      label: m.tags_loading({}, say),
      title: m.tags_loading_title({}, say),
      known: false,
    };
  const count = snapshot.list.tags.length;
  return {
    variant: count ? "warning" : "neutral",
    label: m.tags_count({ count }, say),
    title: count
      ? m.tags_some_title({ count }, say)
      : m.tags_none_title({}, say),
    known: true,
  };
}

/**
 * 一覧の行の区分。`missing` は適用中の Project の札だが、その機器の id が
 * Project に無い（機器を消した・作り直した）。`other_project` は別の Project
 * の札。どちらも同じ Project の機器の id で当たらないので先頭に出す（§3 の 5）。
 */
export type TagRowKind = "missing" | "other_project" | "current";

export interface TagRow {
  tag: EquipmentTag;
  kind: TagRowKind;
  /** 区分の文（色だけに頼らない）。`current` は空。 */
  kindText: string;
  code: string;
  name: string;
  placedBy: string;
  placedFrom: string;
  time: string;
  reason: string;
}

const KIND_ORDER: Record<TagRowKind, number> = {
  missing: 0,
  other_project: 1,
  current: 2,
};

const KIND_TEXT: Record<TagRowKind, string> = {
  missing: "適用中の Project に無い機器",
  other_project: "別の Project の札",
  current: "",
};

/**
 * 一覧の行。Project に無い機器の札（`missing`・`other_project`）を先頭に、
 * その後に適用中の Project の札を、それぞれ機器番号・掛けた時刻の順に並べる。
 * 名称は適用中の Project の機器から引き、当たらなければ空にする（機器番号は
 * 掛けたときのもの）。
 */
export function tagListRows(
  tags: readonly EquipmentTag[],
  projectId: string,
  equipment: readonly { id: string; name: string }[],
): TagRow[] {
  const names = new Map(equipment.map((item) => [item.id, item.name]));
  return tags
    .map((tag): TagRow => {
      const kind: TagRowKind =
        tag.projectId !== projectId
          ? "other_project"
          : names.has(tag.equipmentId)
            ? "current"
            : "missing";
      return {
        tag,
        kind,
        kindText: KIND_TEXT[kind],
        code: tag.equipmentCode,
        name: kind === "current" ? (names.get(tag.equipmentId) ?? "") : "",
        placedBy: tagPlacedByText(tag),
        placedFrom: tag.placedFrom.name,
        time: formatTagTime(tag.placedAtMs),
        reason: tag.reason,
      };
    })
    .sort(
      (a, b) =>
        KIND_ORDER[a.kind] - KIND_ORDER[b.kind] ||
        a.code.localeCompare(b.code, "ja") ||
        a.tag.placedAtMs - b.tag.placedAtMs ||
        a.tag.id.localeCompare(b.tag.id),
    );
}
