// #661. Run after building packages/engine/pkg with wasm-bindgen --target web.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { HwpDoc, initEngineSync } from "../packages/engine/index.js";

const bytes = (rel) => readFileSync(new URL("../" + rel, import.meta.url));
initEngineSync({ module: bytes("packages/engine/pkg/hwp_wasm_bg.wasm") });

const doc = HwpDoc.open(bytes("corpus/hwpx/FormattingShowcase.hwpx"));
try {
  const prior = doc.toHwpx();
  const full = doc.formIR();
  const table = full.sections[0].tables[0];
  assert.equal(full.version, 1);
  assert.equal(table.id, "s0/b6");
  assert.deepEqual(table.grid[1][1], { covered: [0, 0] });
  assert.deepEqual(table.grid[0][0], { active: 0 });
  assert.equal(table.cells.length, doc.tableGrid(0, 6).cells.length);
  assert.equal(full.styles.cells[table.cells[0].formatRef].verticalAlign, "CENTER");
  assert.equal(table.cells[0].height, 5772);
  assert.equal(table.props.cellSpacing, 0);
  assert.equal(table.props.treatAsChar, false);
  const ai = doc.formIR("ai");
  const small = ai.sections[0].tables[0];
  assert.equal("grid" in small, false);
  assert.deepEqual(small.cells[0].span, [2, 2]);
  assert.deepEqual(ai.styles, full.styles);
  assert.ok(JSON.stringify(ai).length < JSON.stringify(full).length);
  const html = doc.formIR("html");
  assert.match(html, /<table data-id="s0\/b6">/);
  assert.match(html, /rowspan="2" colspan="2"><p /);
  assert.equal(html.match(/<td /g).length, 5);
  assert.throws(() => doc.formIR("unknown"), { code: "form_ir" });
  assert.deepEqual(doc.toHwpx(), prior);
} finally {
  doc.free();
}

for (const path of ["benchmarks/benchmark.hwp", "benchmarks/benchmark1.hwp", "benchmarks/benchmark1.hwpx"]) {
  const handle = HwpDoc.open(bytes(path), path);
  try {
    const ir = handle.formIR();
    const nested = ir.sections.flatMap((s) => s.tables).flatMap((t) => t.cells)
      .flatMap((c) => c.blocks).find((b) => b.table)?.table;
    assert.match(nested.id, /^s\d+\/b\d+\/r\d+c\d+\/b\d+$/);
    assert.ok(handle.formIR("html").includes('data-id="' + nested.id + '"'));
  } finally {
    handle.free();
  }
}
console.log("formIR smoke passed (HWPX + HWP, full + ai + html)");
