// A table of 200 columns for the lists, and the CSV it must become.
import { readFileSync } from "node:fs";

const MORE = 190;
const more = Array.from({ length: MORE }, (_, i) => `c${i}`);
const COLUMNS = [
  ["record", "record_name", "string", { maxBytes: 32 }],
  ["batch", "batch_id", "int32"],
  ["at", "triggered_at", "timestamp"],
  ["name", "product", "string", { maxBytes: 60 }],
  ["memo", "memo", "string", { maxBytes: 60, nullable: true }],
  ["big", "big", "int64"],
  ["amount", "amount", "decimal", { precision: 20, scale: 6 }],
  ["real", "real4", "float32"],
  ["double", "real8", "float64"],
  ["flag", "flag", "bool", { nullable: true }],
  ...more.map((name) => [name, name, "int32"]),
];
export const WIDTH = COLUMNS.length;
const MEMOS = [
  "=1+1",
  "+81-3",
  "-5",
  "@SUM(A1)",
  'カンマ, と "引用符"',
  "二行の\nメモ",
  "",
  null,
];

export async function wide(s, rows, maxPageSize = 500) {
  const resourceName = "wide";
  s.pg
    .sql(`create table p.wide(record_name varchar(32) not null, batch_id integer not null,
    triggered_at timestamptz not null, product varchar(60) not null, memo varchar(60), big bigint not null,
    amount numeric(20,6) not null, real4 real not null, real8 double precision not null, flag boolean,
    ${more.map((name) => `${name} integer not null`).join(", ")},
    constraint wide_identity unique(record_name, batch_id)); grant select on p.wide to reader;`);
  add(s, 1, rows);
  const definition = {
    connectionId: s.readFrom.id,
    schema: "p",
    table: "wide",
    allowInsecureLoopback: true,
    mode: "page",
    page: {
      key: ["record", "batch"],
      filters: [{ column: "batch", ops: ["gte", "lte"] }],
      sorts: [[{ column: "batch", direction: "asc" }]],
      maxPageSize,
    },
    columns: COLUMNS.map(([name, column, dataType, x]) => ({
      name,
      column,
      role: "output",
      dataType,
      nullable: false,
      ...x,
    })),
  };
  const resource = await s.hub.resource(resourceName, "dataset", definition);
  await s.newKey(resource);
  const list = await s.server.do("list", { name: resourceName });
  const { hubId, key, name, contractVersion } = list;
  return { hubId, key, name, contractVersion, args: [], filters: [], sort: 0 };
}

export function add(s, from, to) {
  const memos = MEMOS.map((memo) =>
    memo === null ? "null" : `'${memo}'`,
  ).join(", ");
  s.pg
    .sql(`insert into p.wide select 'line1', i, '2027-01-01 00:00:00.123+09'::timestamptz + i * interval '1 minute',
    '製品「あ」' || i, (array[${memos}])[i % 8 + 1], 9007199254740993 + i, 12345678901234.123456 + i,
    i * 0.1, i * 0.1, case i % 3 when 0 then true when 1 then false end,
    ${more.map((_, i) => `i + ${i}`).join(", ")} from generate_series(${from}, ${to}) i;`);
}

/** The cells of a CSV: null for an empty one that is not quoted. */
export function parse(path) {
  const text = readFileSync(path, "utf8");
  const rows = [];
  let [row, cell, quoted, inside] = [[], "", false, false];
  for (let i = 1; i < text.length; i++) {
    const c = text[i];
    if (inside) {
      if (c !== '"') cell += c;
      else if (text[i + 1] === '"') cell += text[++i];
      else inside = false;
    } else if (c === '"') inside = quoted = true;
    else if (c === "," || c === "\r") {
      row.push(cell === "" && !quoted ? null : cell);
      [cell, quoted] = ["", false];
      if (c === "\r") {
        rows.push(row);
        row = [];
        i++;
      }
    } else cell += c;
  }
  return {
    bom: text[0] === "\ufeff",
    rows,
    ended: row.length === 0 && cell === "",
  };
}

/** The rows as PostgreSQL has them, as the CSV should say them. */
export function expected(s, from, to) {
  const list = COLUMNS.map(([, column, type]) =>
    type === "timestamp"
      ? `to_char(${column} at time zone 'Asia/Tokyo', 'YYYY-MM-DD HH24:MI:SS.US')`
      : type === "string"
        ? `case when ${column} ~ '^[=+@\\-\\t\\r\\n]' then '''' || ${column} else ${column} end`
        : `${column}::text`,
  );
  const rows = s.pg
    .sql(`select json_build_array(${list.slice(0, 90).join(", ")})::text || '|' ||
    json_build_array(${list.slice(90, 180).join(", ")})::text || '|' ||
    json_build_array(${list.slice(180).join(", ")})::text
    from p.wide where batch_id between ${from} and ${to} order by batch_id`);
  return rows
    .split(/\r?\n/)
    .map((line) => JSON.parse(line.replaceAll("]|[", ", ")));
}
