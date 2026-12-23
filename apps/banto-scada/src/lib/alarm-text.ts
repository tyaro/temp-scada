import type { AlarmConditionDisplay } from "./alarm-mirror";
import type { DisplayLocale } from "./localization.svelte";

/**
 * 「現在」の一覧と最新の警報の帯に出す、警報の名前とメッセージ（#607 L5b-2）。
 * 仕様: docs/design/runtime/alarm-translation.md §3.3・§5.3
 *
 * `applied.displays` は原文のまま、訳は `applied.texts` に別に持つ。履歴は `displays` だけを
 * 使うので、言語を切り替えても訳を直しても変わらない。
 */

/** condition の id → 言語 → 訳。host が今の写しの定義に合うものだけを渡す。 */
export type AlarmTexts = Readonly<
  Record<
    string,
    Partial<
      Record<
        DisplayLocale,
        { readonly name?: string; readonly message?: string }
      >
    >
  >
>;

export interface AlarmText {
  name: string;
  message: string;
  /** 訳を出したときの、その言語。原文なら無い。 */
  nameLang?: DisplayLocale;
  messageLang?: DisplayLocale;
}

/** 欄ごとに訳を選び、無ければ原文（名前は、それも無ければ id）。`locale` が null なら原文。 */
export function alarmTextOf(
  applied: {
    readonly displays: Readonly<
      Record<string, Pick<AlarmConditionDisplay, "name" | "message">>
    >;
    readonly texts?: AlarmTexts;
  } | null,
  id: string,
  locale: DisplayLocale | null,
): AlarmText {
  const own = <T>(map: Readonly<Record<string, T>> | undefined) =>
    map && Object.hasOwn(map, id) ? map[id] : undefined;
  const original = own(applied?.displays);
  const translated = locale ? own(applied?.texts)?.[locale] : undefined;
  const message = original?.message ?? "";
  return {
    name: translated?.name ?? original?.name ?? id,
    // 原文が空のメッセージは、訳があっても空のまま。
    message: message && (translated?.message ?? message),
    ...(locale && translated?.name !== undefined ? { nameLang: locale } : {}),
    ...(locale && message && translated?.message !== undefined
      ? { messageLang: locale }
      : {}),
  };
}
