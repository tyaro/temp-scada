import type { AlarmBuzzerSound } from "./alarm-mirror";
import type { DisplayLocale } from "./localization.svelte";
import * as m from "./paraglide/messages.js";

/**
 * 警報の端末設定（docs/design/runtime/alarm-terminal-settings.md §2・§6・§7）の画面側の
 * 純粋な関数。値の形は host（`crates/scada-host/src/alarm_terminal/alarm_settings.rs`・
 * `alarm_sound.rs`、`alarm_service.rs` の `AlarmSettingsView`）の serde（camelCase）に合わせる。
 * 範囲の検査は host が正で、画面は同じ規則で先に示すだけ。
 */

export type AlarmRetentionKind = "days" | "count";

export interface AlarmSettings {
  readonly retention: {
    readonly kind: AlarmRetentionKind;
    readonly days: number;
    readonly count: number;
  };
  readonly reread: {
    readonly intervalSec: number;
    readonly timeoutSec: number;
    readonly failureLimitSec: number;
    readonly reconnectFailures: number;
  };
}

export type AlarmSoundSetting =
  | { readonly kind: "default" }
  | {
      readonly kind: "custom";
      readonly name: string;
      readonly size: number;
      readonly hash: string;
    };

export type AlarmSoundFallback = NonNullable<AlarmBuzzerSound["fallback"]>;

export type AlarmSettingsWarning =
  "retentionKind" | "retentionDays" | "retentionCount" | "reread" | "sound";

/** `alarm_settings_get` などの戻り値（`AlarmSettingsView`）。 */
export interface AlarmSettingsView extends AlarmSettings {
  readonly sound: AlarmSoundSetting;
  readonly soundFallback: AlarmSoundFallback | null;
  readonly warnings: readonly AlarmSettingsWarning[];
  /** 監視中の Project が無い・DB を読めないときは null。 */
  readonly retentionStatus: {
    readonly eventCount: number;
    readonly oldestAtMs: number | null;
  } | null;
}

/** 既定値（§2）。 */
export const ALARM_SETTINGS_DEFAULTS: AlarmSettings = {
  retention: { kind: "days", days: 365, count: 1_000_000 },
  reread: {
    intervalSec: 10,
    timeoutSec: 5,
    failureLimitSec: 30,
    reconnectFailures: 3,
  },
};

/** 範囲（§2）。期限・連続失敗の期限は周期との関係も見る。 */
export const ALARM_SETTINGS_RANGES = {
  days: [1, 3650],
  count: [10_000, 10_000_000],
  intervalSec: [2, 300],
  failureLimitMaxSec: 3600,
  reconnectFailures: [1, 10],
} as const;

/** 画面の入力欄（文字のまま持つ）。 */
export interface AlarmSettingsForm {
  kind: AlarmRetentionKind;
  days: string;
  count: string;
  intervalSec: string;
  timeoutSec: string;
  failureLimitSec: string;
  reconnectFailures: string;
}

export type AlarmSettingsField = Exclude<keyof AlarmSettingsForm, "kind">;

export function alarmSettingsForm(settings: AlarmSettings): AlarmSettingsForm {
  return {
    kind: settings.retention.kind,
    days: String(settings.retention.days),
    count: String(settings.retention.count),
    intervalSec: String(settings.reread.intervalSec),
    timeoutSec: String(settings.reread.timeoutSec),
    failureLimitSec: String(settings.reread.failureLimitSec),
    reconnectFailures: String(settings.reread.reconnectFailures),
  };
}

/** 半角・全角の数字だけの整数（区切りのカンマは許す）。それ以外は null。 */
export function parseSettingInteger(text: string): number | null {
  const normalized = text
    .trim()
    .replace(/[０-９]/g, (digit) =>
      String.fromCharCode(digit.charCodeAt(0) - 0xfee0),
    )
    .replace(/[,，]/g, "");
  if (!/^\d+$/.test(normalized)) return null;
  const value = Number(normalized);
  return Number.isSafeInteger(value) ? value : null;
}

/** 数の書き方（桁の区切り）は日本語と英語で同じ。 */
const numberText = (value: number) => value.toLocaleString("ja-JP");

export type AlarmSettingsUnit = keyof typeof UNITS;
/** 欄の単位。英語は範囲の文にも使うので複数形。 */
const UNITS = {
  days: { ja: "日", en: "days" },
  count: { ja: "件", en: "events" },
  seconds: { ja: "秒", en: "seconds" },
  times: { ja: "回", en: "times" },
} as const;

/** 欄の名前に単位を添える。 */
export function alarmSettingsFieldLabel(
  label: string,
  unit: AlarmSettingsUnit,
  locale: DisplayLocale = "ja",
): string {
  return locale === "en"
    ? `${label} (${UNITS[unit].en})`
    : `${label}（${UNITS[unit].ja}）`;
}

/** 範囲の文字（欄の下の案内と、範囲外の文の両方に使う）。 */
export function alarmSettingsRangeText(
  [min, max]: readonly [number, number],
  unit: AlarmSettingsUnit,
  locale: DisplayLocale = "ja",
): string {
  const between = locale === "en" ? "–" : "〜";
  return `${numberText(min)}${between}${numberText(max)} ${UNITS[unit][locale]}`;
}

const integerText = (locale: DisplayLocale) =>
  locale === "en" ? "Enter a whole number." : "整数を入れてください。";

function range(
  value: number | null,
  limits: readonly [number, number],
  unit: AlarmSettingsUnit,
  locale: DisplayLocale,
): string | null {
  if (value === null) return integerText(locale);
  if (value >= limits[0] && value <= limits[1]) return null;
  const text = alarmSettingsRangeText(limits, unit, locale);
  return locale === "en" ? `Enter ${text}.` : `${text}で入れてください。`;
}

export type AlarmSettingsValidation =
  | { readonly ok: true; readonly settings: AlarmSettings }
  | {
      readonly ok: false;
      readonly errors: Partial<Record<AlarmSettingsField, string>>;
    };

/**
 * 入力欄を保存値にする（§2 の範囲と相互の関係）。種類で使わない方の値も残すので、
 * 日数・件数はどちらも検査する。期限・連続失敗の期限は周期が正しいときだけ関係を見る。
 */
export function validateAlarmSettingsForm(
  form: AlarmSettingsForm,
  locale: DisplayLocale = "ja",
): AlarmSettingsValidation {
  const en = locale === "en";
  const r = ALARM_SETTINGS_RANGES;
  const days = parseSettingInteger(form.days);
  const count = parseSettingInteger(form.count);
  const intervalSec = parseSettingInteger(form.intervalSec);
  const timeoutSec = parseSettingInteger(form.timeoutSec);
  const failureLimitSec = parseSettingInteger(form.failureLimitSec);
  const reconnectFailures = parseSettingInteger(form.reconnectFailures);
  const errors: Partial<Record<AlarmSettingsField, string>> = {};
  const set = (field: AlarmSettingsField, message: string | null) => {
    if (message) errors[field] = message;
  };
  set("days", range(days, r.days, "days", locale));
  set("count", range(count, r.count, "count", locale));
  const intervalError = range(intervalSec, r.intervalSec, "seconds", locale);
  set("intervalSec", intervalError);
  const interval = intervalError ? null : intervalSec;
  if (timeoutSec === null) set("timeoutSec", integerText(locale));
  else if (interval === null) {
    if (timeoutSec < 1)
      set(
        "timeoutSec",
        en ? "Enter 1 second or more." : "1 秒以上で入れてください。",
      );
  } else
    set(
      "timeoutSec",
      timeoutSec < 1 || timeoutSec > interval
        ? en
          ? `Enter 1–${interval} seconds (no longer than the interval).`
          : `1〜${interval} 秒（周期以下）で入れてください。`
        : null,
    );
  if (failureLimitSec === null) set("failureLimitSec", integerText(locale));
  else {
    const min = interval === null ? 4 : interval * 2;
    set(
      "failureLimitSec",
      failureLimitSec < min || failureLimitSec > r.failureLimitMaxSec
        ? interval === null
          ? en
            ? `Enter ${r.failureLimitMaxSec} seconds or less (at least twice the interval).`
            : `${r.failureLimitMaxSec} 秒以下（周期の 2 倍以上）で入れてください。`
          : en
            ? `Enter ${min}–${r.failureLimitMaxSec} seconds (at least twice the interval).`
            : `${min}〜${r.failureLimitMaxSec} 秒（周期の 2 倍以上）で入れてください。`
        : null,
    );
  }
  set(
    "reconnectFailures",
    range(reconnectFailures, r.reconnectFailures, "times", locale),
  );
  if (Object.keys(errors).length) return { ok: false, errors };
  return {
    ok: true,
    settings: {
      retention: { kind: form.kind, days: days!, count: count! },
      reread: {
        intervalSec: intervalSec!,
        timeoutSec: timeoutSec!,
        failureLimitSec: failureLimitSec!,
        reconnectFailures: reconnectFailures!,
      },
    },
  };
}

/** 変更が拒まれた理由のうち、権限（認証）によるもの。以後は読むだけにする。 */
export function isAlarmSettingsPermissionRefusal(reason: string): boolean {
  return [
    "unauthorized",
    "forbidden",
    "auth_unavailable",
    "auth_failed",
    "auth_phase_unavailable",
  ].includes(reason);
}

type Text = Readonly<Record<DisplayLocale, string>>;

const WAV_REJECTIONS: Readonly<Record<string, Text>> = {
  tooLarge: {
    ja: "ファイルが 1 MB を超えています",
    en: "the file is larger than 1 MB",
  },
  notWav: {
    ja: "WAV ファイルではありません",
    en: "the file is not a WAV file",
  },
  outOfBounds: {
    ja: "ファイルの中身が壊れています",
    en: "the file is damaged",
  },
  noFormat: {
    ja: "音の形式が書かれていません",
    en: "the file does not say its sound format",
  },
  extensible: {
    ja: "拡張形式の WAV には対応していません",
    en: "extensible WAV files are not supported",
  },
  compressed: {
    ja: "圧縮された WAV には対応していません（リニア PCM のみ）",
    en: "compressed WAV files are not supported, only linear PCM",
  },
  unsupportedBits: {
    ja: "対応していないビット数です（8・16 ビットのみ）",
    en: "only 8 and 16 bits are supported",
  },
  unsupportedChannels: {
    ja: "対応していないチャンネル数です（モノラル・ステレオのみ）",
    en: "only mono and stereo are supported",
  },
  malformed: {
    ja: "音の形式の値が食い違っています",
    en: "the values of the sound format do not agree",
  },
  noData: { ja: "音のデータがありません", en: "the file has no sound data" },
  tooLong: {
    ja: "音が 5 秒を超えています",
    en: "the sound is longer than 5 seconds",
  },
};

const AUTH_UNKNOWN: Text = {
  ja: "認証を確かめられないため端末設定を変更できません。",
  en: "The terminal settings cannot be changed because the sign-in cannot be checked.",
};
const NO_ALARMS: Text = {
  ja: "この端末では警報を利用できないため、端末設定を使えません。",
  en: "The terminal settings cannot be used because alarms are not available on this terminal.",
};

/** 音も含めて変更の口が無い版で、画面が使う理由（host は返さない）。 */
export const ALARM_SETTINGS_READ_ONLY = "readOnlyVersion";

const REASONS: Readonly<Record<string, Text>> = {
  [ALARM_SETTINGS_READ_ONLY]: {
    ja: "この版では端末設定を変更できません。",
    en: "The terminal settings cannot be changed in this version.",
  },
  unauthorized: {
    ja: "端末設定の変更には Admin でのログインが必要です。",
    en: "Sign in as Admin to change the terminal settings.",
  },
  forbidden: {
    ja: "端末設定の変更は Admin だけが行えます。",
    en: "Only Admin can change the terminal settings.",
  },
  auth_unavailable: AUTH_UNKNOWN,
  auth_failed: AUTH_UNKNOWN,
  auth_phase_unavailable: {
    ja: "認証の切替中のため端末設定を変更できません。",
    en: "The terminal settings cannot be changed while the sign-in method is being switched.",
  },
  invalidSettings: {
    ja: "値が範囲外のため保存しませんでした。",
    en: "Nothing was saved because a value is out of range.",
  },
  buzzerRinging: {
    ja: "ブザーが鳴っている間は試しに鳴らせません。",
    en: "The sound cannot be tested while the buzzer is sounding.",
  },
  soundUnreadable: {
    ja: "選んだファイルを読めませんでした。",
    en: "The chosen file could not be read.",
  },
  terminalUnavailable: {
    ja: "この端末の設定ファイルを開けないため、端末設定を使えません。",
    en: "The terminal settings cannot be used because the settings file of this terminal cannot be opened.",
  },
  alarmUnavailable: NO_ALARMS,
  noDataDir: NO_ALARMS,
};

const own = (table: Readonly<Record<string, Text>>, key: string) =>
  Object.hasOwn(table, key) ? table[key] : undefined;

/** host の拒否の理由（`src-tauri/src/alarm.rs` の `reason` / `refusal`）の文字。 */
export function alarmSettingsReasonText(
  reason: string,
  locale: DisplayLocale = "ja",
): string {
  const en = locale === "en";
  if (reason.startsWith("invalidSound:")) {
    const detail =
      own(WAV_REJECTIONS, reason.slice("invalidSound:".length))?.[locale] ??
      reason;
    return en
      ? `This sound cannot be used (${detail}).`
      : `この音は使えません（${detail}）。`;
  }
  return (
    own(REASONS, reason)?.[locale] ??
    (en
      ? `The terminal settings could not be handled (${reason}).`
      : `端末設定を扱えませんでした（${reason}）。`)
  );
}

/**
 * いまの音の表示（既定のビープか、取り込んだファイルの名前）。`recorded` はファイルの
 * 名前で、言語は分からない。
 */
export function alarmSoundLabel(
  sound: AlarmSoundSetting,
  locale: DisplayLocale = "ja",
): { readonly text: string; readonly recorded?: boolean }[] {
  const en = locale === "en";
  if (sound.kind !== "custom")
    return [{ text: en ? "default beep" : "既定のビープ" }];
  return [
    { text: en ? "imported file “" : "取り込んだファイル「" },
    { text: sound.name, recorded: true },
    { text: en ? "”" : "」" },
  ];
}

const FALLBACKS: Readonly<Record<AlarmSoundFallback, Text>> = {
  fileUnreadable: {
    ja: "取り込んだファイルが無いか読めないため、既定のビープで鳴らしています。",
    en: "The default beep is used because the imported file is missing or cannot be read.",
  },
  hashMismatch: {
    ja: "取り込んだファイルが設定の内容と違うため、既定のビープで鳴らしています。",
    en: "The default beep is used because the imported file differs from the settings.",
  },
  invalidWav: {
    ja: "取り込んだファイルが WAV の検査に通らないため、既定のビープで鳴らしています。",
    en: "The default beep is used because the imported file is not a WAV file that can be used.",
  },
};

export function alarmSoundFallbackText(
  fallback: AlarmSoundFallback,
  locale: DisplayLocale = "ja",
): string {
  return FALLBACKS[fallback][locale];
}

/** §5: 代替のときにヘッダーと一覧の窓に示す文字。 */
export function alarmSoundFallbackNotice(
  sound: AlarmBuzzerSound | null | undefined,
  locale: DisplayLocale = "ja",
): string | null {
  return sound?.fallback ? m.alarm_sound_fallback({}, { locale }) : null;
}

const WARNINGS: Readonly<Record<AlarmSettingsWarning, Text>> = {
  retentionKind: {
    ja: "保持の上限の種類が不正だったため、既定（日数）に戻しました。",
    en: "The way the history is limited was not valid and was reset to the default (days).",
  },
  retentionDays: {
    ja: "保持の日数が範囲外だったため、既定値に戻しました。",
    en: "The days to keep were out of range and were reset to the default.",
  },
  retentionCount: {
    ja: "保持の件数が範囲外だったため、既定値に戻しました。",
    en: "The number of events to keep was out of range and was reset to the default.",
  },
  reread: {
    ja: "値の読み直しの設定が範囲外だったため、4 つとも既定値に戻しました。",
    en: "The reread settings were out of range, so all four were reset to the defaults.",
  },
  sound: {
    ja: "ブザーの音の設定が不正だったため、既定のビープに戻しました。",
    en: "The buzzer sound setting was not valid and was reset to the default beep.",
  },
};

/** 読込み時に既定値へ戻した組（§2）の文字。 */
export function alarmSettingsWarningText(
  warning: AlarmSettingsWarning,
  locale: DisplayLocale = "ja",
): string {
  return WARNINGS[warning][locale];
}

/** 保持の現況の文字。日時は、月と日を取り違えない年からの並びを両方の言語で使う。 */
export function alarmRetentionStatusText(
  status: AlarmSettingsView["retentionStatus"],
  locale: DisplayLocale = "ja",
  timeZone?: string,
): string {
  const en = locale === "en";
  if (!status)
    return en
      ? "The current state cannot be shown because no Project is monitored or the history cannot be read."
      : "監視中の Project が無いか、履歴を読めないため、現況を示せません。";
  const events = numberText(status.eventCount);
  const count = en ? `Events now: ${events}` : `いまのイベント ${events} 件`;
  if (status.oldestAtMs === null)
    return en
      ? `${count} (none that can be deleted)`
      : `${count}（消す対象のイベントはありません）`;
  const oldest = new Date(status.oldestAtMs).toLocaleString("ja-JP", {
    timeZone,
  });
  return en
    ? `${count}, oldest event ${oldest}`
    : `${count}・いちばん古いイベント ${oldest}`;
}

/**
 * 入口（メニュー・一覧の窓の「端末設定」）を押せない理由。端末設定は host が持つので、
 * host の無いブラウザ版では押せない。押せるときは null。
 */
export function alarmSettingsEntryReason(
  feed: { readonly alarmSettings?: unknown } | undefined,
  locale: DisplayLocale = "ja",
): string | null {
  return feed?.alarmSettings
    ? null
    : m.alarm_settings_desktop_only({}, { locale });
}
