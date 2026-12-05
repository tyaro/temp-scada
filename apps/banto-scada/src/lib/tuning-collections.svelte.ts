/**
 * いま「この窓で収集」しているチューニングの窓の一覧（instrument-faceplate §5
 * の「収集中一覧」、#311 F6c）。窓ごとに収集中の間だけ載り、停止・窓を
 * 閉じる・窓で集める slot が無くなると外れる（クリアは点を消すだけで収集は続く）。どの窓の一覧からも前面化と停止ができる。
 */
export type TuningCollection = {
  /** 窓ごとに一意。 */
  readonly key: string;
  readonly equipmentId: string;
  /** 機器番号と名称。 */
  readonly title: string;
  readonly startedMs: number;
  readonly count: number;
  stop(): void;
  front(): void;
};

let entries = $state.raw<readonly TuningCollection[]>([]);

export const tuningCollections = {
  get entries() {
    return entries;
  },
  /** 載せる・更新する（同じ鍵は置き換え、順は最初に載せた順）。 */
  put(entry: TuningCollection) {
    const at = entries.findIndex((item) => item.key === entry.key);
    entries =
      at < 0
        ? [...entries, entry]
        : entries.map((item, index) => (index === at ? entry : item));
  },
  remove(key: string) {
    if (entries.some((item) => item.key === key))
      entries = entries.filter((item) => item.key !== key);
  },
};
