/**
 * CSV の書き出しの 1 件（S10b B5b）。窓を閉じても続くので、一覧の部品の外で持つ。
 * 中止は頼むだけで、答えが返るまでは「やめた」と言わない: ファイルが出来上がる直前なら
 * 間に合わない。
 */
import {
  datasetIssue,
  type DatasetHost,
  type DatasetIssue,
  type DatasetQuery,
} from "./datasets";

const POLL_MS = 500;

export class DatasetExporter {
  /** 書いている一覧の名前。書いていなければ null。 */
  name = $state<string | null>(null);
  rows = $state(0);
  cancelling = $state(false);
  result = $state.raw<{ text: string; failed: boolean } | null>(null);

  constructor(private readonly host: () => DatasetHost) {}

  /** 書けなかったときは、その理由。 */
  async start(query: DatasetQuery): Promise<DatasetIssue | undefined> {
    if (this.name !== null) return undefined;
    this.name = query.name;
    this.rows = 0;
    this.cancelling = false;
    this.result = null;
    let asking = false;
    const timer = setInterval(() => {
      if (asking) return;
      asking = true;
      this.host()
        .exportRows()
        // 件数が読めなくても、書き出しの答えは別に来る。
        .then(
          (rows) => (this.rows = rows ?? this.rows),
          () => undefined,
        )
        .finally(() => (asking = false));
    }, POLL_MS);
    try {
      const done = await this.host().export(query);
      this.result = done && {
        text: `「${query.name}」の ${done.rows} 件を CSV に書き出しました。`,
        failed: false,
      };
    } catch (error) {
      if (isCancelled(error)) {
        this.result = {
          text: "CSV の書き出しをやめました。ファイルは作っていません（前からあったファイルはそのままです）。",
          failed: false,
        };
        return undefined;
      }
      const issue = datasetIssue(error);
      this.result = {
        text: `CSV に書き出せませんでした。${issue.text}`,
        failed: true,
      };
      return issue;
    } finally {
      clearInterval(timer);
      this.name = null;
    }
    return undefined;
  }

  async cancel(): Promise<void> {
    if (this.name === null || this.cancelling) return;
    this.cancelling = true;
    try {
      await this.host().cancelExport();
    } catch {
      // もう一度押せるようにする。
      this.cancelling = false;
    }
  }
}

const isCancelled = (error: unknown) =>
  typeof error === "object" &&
  error !== null &&
  (error as { kind?: unknown }).kind === "cancelled";
