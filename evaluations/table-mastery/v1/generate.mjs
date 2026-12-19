import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { form } from "./forms.mjs";
import { hwpx } from "./hwpx.mjs";

export const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");
export const file = (path) => new URL(path, import.meta.url);
export const jsonl = (rows) => rows.map((r) => JSON.stringify(r)).join("\n") + "\n";

export function requestHash({ case_id, source_sha256, instruction }) {
  return sha(JSON.stringify({ version: 1, case_id, source_sha256, instruction, intent_version: 0 }));
}

function mock(source, task) {
  const commands = task.targets.map((t) => {
    const precondition = { revision: 0, expect: {} };
    if (t.property === "append") {
      precondition.expect = t.before;
      return { intent: "TableAppendRow", section: 0, index: t.block, precondition };
    }
    const { row, col } = t.path.at(-1);
    let table = source.table,
      c;
    for (const s of t.path) {
      c = table.rows[s.row][s.col];
      table = c.inner;
    }
    precondition.expect.text = c.runs.map((r) => r.text).join("");
    const runs = c.runs.map(({ text, style }, i) => ({
      text: i === t.run ? t.after : text,
      ...(style % 2 ? { bold: true } : {}),
    }));
    return {
      intent: "SetTableCellRuns",
      section: 0,
      index: 1,
      row,
      col,
      ...(t.path.length > 1 ? { path: t.path } : {}),
      runs,
      precondition,
    };
  });
  return {
    case_id: task.case_id,
    request_sha256: requestHash(task),
    model: "synthetic-v1",
    raw: JSON.stringify(commands),
    finish_reason: "stop",
    usage: { input_tokens: 0, output_tokens: 0 },
    cost_usd: 0,
  };
}

// Post-commit faults are driven by the test adapter only. Never execute controls from JSONL.
function negative(record) {
  const batch = JSON.parse(record.raw);
  switch (record.case_id) {
    case "F01-T1":
      return { ...record, raw: '[{"intent":' };
    case "F08-T1":
      batch[0].path[0].col = 1;
      break;
    case "F02-T3":
      batch[1].runs[0].text = "3,501";
      break;
    case "F03-T1":
      return { ...record, test_fault: "neighbor_style" };
    case "F10-T3":
      return { ...record, test_fault: "extra_page" };
    case "F17-T5":
      return { ...record, test_fault: "lost_on_reopen" };
    default:
      return record;
  }
  return { ...record, raw: JSON.stringify(batch) };
}

export function fixtures() {
  const files = new Map(),
    forms = [],
    tasks = [],
    records = [];
  for (let n = 1; n <= 20; n++) {
    const source = form(n);
    const { id, kind, title } = source;
    const bytes = hwpx(source);
    const path = `forms/${id}.hwpx`;
    files.set(path, bytes);
    const source_sha256 = sha(bytes);
    forms.push({ id, kind, title, path, source_sha256 });
    for (const [i, entry] of source.tasks.entries()) {
      const task = {
        case_id: `${id}-T${i + 1}`,
        form: id,
        source_sha256,
        ...entry,
        protected: ["all_except_targets", "styles", "objects", "merges", "nested_tables", "body"],
        layout: {
          pages: kind === "paged" ? 2 : 1,
          repeat: kind === "paged",
          tolerance_px: 0,
          allowed: entry.work === "append" ? "one_template_row" : "target_glyphs",
        },
      };
      tasks.push(task);
      records.push(mock(source, task));
    }
  }
  files.set(
    "manifest.json",
    JSON.stringify({ version: 1, origin: "synthetic", redistribution_allowed: true, forms }, null, 2) + "\n",
  );
  files.set("tasks.jsonl", jsonl(tasks));
  files.set("correct.jsonl", jsonl(records));
  files.set("negative.jsonl", jsonl(records.map(negative)));
  return files;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  for (const [path, content] of fixtures()) {
    if (process.argv.includes("--write")) writeFileSync(file(path), content);
    else if (!readFileSync(file(path)).equals(Buffer.from(content))) throw Error("fixture drift " + path);
  }
  console.log("20 forms / 100 tasks / 2 recordings");
}
