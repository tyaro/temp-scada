import { describe, expect, it } from "vitest";
import {
  appendBatchValue,
  batchValuesText,
  editedBatchValues,
  MAX_BATCH_VALUES,
  parseBatchValues,
} from "./batch-values";

describe("記録する値の欄", () => {
  it("書き出した文を同じ値に読む", () => {
    const values = [
      { column: "speed", tag: "PLC.SPEED" },
      { column: "speed_2", tag: "LINE 1, 速度 (m/min)" },
      { column: "s3", tag: " 前後の空白も名前 " },
    ];
    expect(parseBatchValues(batchValuesText(values))).toEqual(values);
  });

  it("表計算の貼り付けと、手で書いた区切りを読む", () => {
    expect(
      parseBatchValues(
        "a\tPLC.A\r\n\r\nb, PLC.B\r\n  c   PLC C\r\nd \tPLC.D\r\n",
      ),
    ).toEqual([
      { column: "a", tag: "PLC.A" },
      { column: "b", tag: "PLC.B" },
      { column: "c", tag: "PLC C" },
      { column: "d", tag: "PLC.D" },
    ]);
  });

  it("直す行を言う", () => {
    for (const [text, message] of [
      ["", "1 行以上"],
      [" \n\t", "1 行以上"],
      ["a\tA\nb", "2 行目に、列の名前とタグ"],
      ["a\t", "1 行目に、列の名前とタグ"],
      ["\tA", "1 行目に、列の名前とタグ"],
      ["a\tA\tメモ", "1 行目に、列の名前とタグのほか"],
      ["a\tA\t", "1 行目に、列の名前とタグのほか"],
      ["a\t\tA", "1 行目に、列の名前とタグのほか"],
      ["列\tタグ\na\tA", "1 行目の列の名前は、英小文字"],
      ["Speed\tA", "英小文字で始まる"],
      [`${"a".repeat(64)}\tA`, "63 文字まで"],
      [`a\t${"A".repeat(1025)}`, "1 行目のタグは 1024 文字"],
      ["a\tA\n\nb\tB\na\tC", "4 行目の列は、1 行目と同じです: a"],
    ])
      expect(() => parseBatchValues(text), text).toThrow(message);
  });

  it("256 行まで読む", () => {
    const text = (length: number) =>
      batchValuesText(
        Array.from({ length }, (_, n) => ({ column: `v${n}`, tag: `T${n}` })),
      );
    expect(parseBatchValues(text(MAX_BATCH_VALUES))).toHaveLength(256);
    expect(() => parseBatchValues(text(257))).toThrow("今は 257 行");
  });

  it("末尾へ 1 行足す", () => {
    const value = { column: "b", tag: "B" };
    expect(appendBatchValue("", value)).toBe("b\tB");
    expect(appendBatchValue(" \n", value)).toBe("b\tB");
    expect(appendBatchValue("a\tA\n\n", value)).toBe("a\tA\nb\tB");
    expect(appendBatchValue("a\tA\r\n \t\r\n", value)).toBe("a\tA\nb\tB");
  });

  it("足しても、書いてあるタグの名前を変えない", () => {
    for (const tag of ["A ", " A", "A\u3000", "A\u00a0 ", "A\u2028"])
      for (const end of ["", "\n", "\n \n"]) {
        const before = [{ column: "a", tag }];
        const added = { column: "b", tag };
        const text = appendBatchValue(batchValuesText(before) + end, added);
        expect(editedBatchValues(text, before)).toEqual([...before, added]);
      }
  });

  it("書けないタグの名前は、変えなければ残し、別の名前にはしない", () => {
    const added = { column: "z", tag: "Z" };
    for (const tag of [
      "A\t",
      "\tA",
      "A\tB",
      "A\nb B",
      "A\r\nb B",
      "A\n",
      "A\nB",
    ]) {
      const before = [{ column: "a", tag }];
      // textarea は改行を \n にそろえる。
      const text = batchValuesText(before).replace(/\r\n?/g, "\n");
      expect(editedBatchValues(text, before)).toEqual(before);
      expect(
        () => editedBatchValues(appendBatchValue(text, added), before),
        JSON.stringify(tag),
      ).toThrow();
      expect(editedBatchValues("z\tZ", before)).toEqual([added]);
      if (/\t/.test(tag))
        expect(() =>
          editedBatchValues(appendBatchValue("", { column: "a", tag }), []),
        ).toThrow("タブ");
    }
  });
});
