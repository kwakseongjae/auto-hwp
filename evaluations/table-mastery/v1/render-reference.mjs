// Separate from task generation and replay. No responses, proposals or exports.
import { readFileSync, writeFileSync } from "node:fs";
import { HwpDoc } from "./engine.mjs";
import { form, reference } from "./forms.mjs";
import { hwpx } from "./hwpx.mjs";
import { file } from "./generate.mjs";
import { layout } from "./observe.mjs";

const gold = {};
function render(id, source) {
  const doc = HwpDoc.open(hwpx(source));
  try {
    const result = layout(doc);
    if (result.errors.length || result.repeated !== (source.kind === "paged")) throw Error(id + " layout");
    gold[id] = result;
  } finally {
    doc.free();
  }
}
for (let n = 1; n <= 20; n++) {
  const source = form(n);
  render(source.id, source);
  source.tasks.forEach((t, i) => render(`${source.id}-T${i + 1}`, reference(source, t)));
}
const path = file("renders.json");
const bytes = JSON.stringify(gold, null, 2) + "\n";
if (process.argv.includes("--write")) writeFileSync(path, bytes);
else if (bytes !== readFileSync(path, "utf8")) throw Error("render reference drift");
