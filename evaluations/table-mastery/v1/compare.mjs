import { isDeepStrictEqual as equal } from "node:util";
import { keyOf } from "./policy.mjs";
import { normalize } from "./observe.mjs";

export function changed(a, b) {
  return [...new Set([...Object.keys(a), ...Object.keys(b)])].filter((k) => !equal(a[k], b[k]));
}

function expectedRow(state, target) {
  const key = keyOf(target),
    table = state.tables[key];
  const { row, height, values } = target.after;
  table.rows++;
  table.rowHeights.push({ ...table.rowHeights.at(-1), height });
  const offset = table.grid.flat().filter((s) => s.active !== undefined).length;
  table.grid.push(values.map((_, col) => ({ active: offset + col })));
  values.forEach((text, col) => {
    const c = structuredClone(state.cells[`${key}/r${row - 1}c${col}`]);
    c.content[0].runs[0].text = text;
    state.cells[`${key}/r${row}c${col}`] = c;
  });
}

const runOf = (state, t) => state.cells[keyOf(t)]?.content[t.paragraph]?.runs?.[t.run];

// An incorrect value inside a permitted run is a value failure. It does not grant
// permission to change another run, an object mark, or the formatting of that run.
export function compare(before, actual, task) {
  const expected = structuredClone(before);
  let value = true;
  const goals = [];
  for (const t of task.targets) {
    if (t.property === "append") {
      expectedRow(expected, t);
      const table = actual.tables[keyOf(t)];
      value &&= table?.rows === t.after.row + 1 && table.cols === t.before.cols;
      for (const [col, text] of t.after.values.entries()) {
        const key = `${keyOf(t)}/r${t.after.row}c${col}`;
        goals.push(key);
        value &&= actual.cells[key]?.content[0]?.runs?.[0]?.text === text;
      }
    } else {
      goals.push(keyOf(t));
      const run = runOf(actual, t);
      value &&= run?.text === normalize(t.after);
      const allowed = runOf(expected, t);
      if (run) {
        allowed.text = run.text;
        // FormIR derives checkbox marks from Unicode, including in a wrong answer.
        allowed.marks = Array.from(run.text).flatMap((ch, at) =>
          "□■☐☑☒❏❑▣✔✓\u{10a04}".includes(ch) ? [{ kind: "checkbox", at }] : [],
        );
      }
    }
  }
  const outside = changed(expected.cells, actual.cells).filter(
    (k) =>
      // A missing requested new cell is a failed insertion, not deletion of an original.
      before.cells[k] || actual.cells[k],
  );
  const global = !equal(before.body, actual.body) || !equal(expected.tables, actual.tables);
  const position = equal(changed(before.cells, actual.cells).sort(), goals.sort());
  return { position, value, outside, global };
}

export function comparePackage(expected, actual, task, state) {
  // Match the serialized target to the observed run independently of the value verdict.
  // Never mask other XML text or attributes. The v1 editable cells have one paragraph.
  for (const t of task.targets) {
    if (t.property !== "text") continue;
    const run = runOf(state, t);
    if (!run) continue;
    const child = (node, name) => node[2].filter((c) => c[0] === name);
    const list = child(expected.cells[keyOf(t)], "hp:subList")[0];
    const para = child(list, "hp:p")[t.paragraph];
    const xmlRun = child(para, "hp:run")[t.run];
    child(xmlRun, "hp:t")[0][2] = run.text ? [run.text] : [];
  }
  return { outside: changed(expected.cells, actual.cells), global: !equal(expected.rest, actual.rest) };
}
