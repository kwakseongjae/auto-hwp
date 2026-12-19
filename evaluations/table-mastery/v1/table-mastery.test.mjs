import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { unzipSync, zipSync } from "fflate";
import { HwpDoc } from "./engine.mjs";
import { file, fixtures, sha } from "./generate.mjs";
import { snapshot, layout, inventory } from "./observe.mjs";
import { replay, replayCase, tasks } from "./replay.mjs";
import { faults } from "./faults.mjs";

const read = (p) => readFileSync(file(p));
const good = read("correct.jsonl").toString();
const records = good.trimEnd().split("\n").map(JSON.parse);
const run = (id, edit = () => {}, hooks = {}) => {
  const r = structuredClone(records.find((r) => r.case_id === id));
  const batch = JSON.parse(r.raw);
  edit(batch);
  r.raw = JSON.stringify(batch);
  return replayCase(
    tasks.find((t) => t.case_id === id),
    r,
    hooks,
  );
};

test("frozen synthetic bytes, tasks, both recordings and independent reference renders", () => {
  for (const [name, content] of fixtures()) assert.deepEqual(read(name), Buffer.from(content), name);
  execFileSync(process.execPath, ["render-reference.mjs"], { cwd: file(".") });
  assert.deepEqual(
    tasks.map((t) => t.case_id),
    Array.from(
      { length: 100 },
      (_, i) => `F${String(Math.floor(i / 5) + 1).padStart(2, "0")}-T${(i % 5) + 1}`,
    ),
  );
  assert.deepEqual(
    Object.fromEntries(
      ["fill", "append", "merged", "checkbox", "preserve"].map((k) => [
        k,
        tasks.filter((t) => t.work === k).length,
      ]),
    ),
    { fill: 31, append: 20, merged: 9, checkbox: 20, preserve: 20 },
  );
});

test("all 20 unedited round trips preserve the whole inventory, body, every active cell and page", () => {
  const { forms } = JSON.parse(read("manifest.json"));
  assert.equal(forms.length, 20);
  const distinct = new Set();
  for (const { id, path, source_sha256, kind } of forms) {
    const bytes = read(path);
    assert.equal(sha(bytes), source_sha256);
    distinct.add(source_sha256);
    const doc = HwpDoc.open(bytes);
    let second;
    try {
      const state = snapshot(doc);
      const rendered = layout(doc);
      assert.deepEqual(rendered.errors, [], id);
      assert.equal(rendered.repeated, kind === "paged", id);
      assert.equal(rendered.pages, kind === "paged" ? 2 : 1);
      const table = state.tables["s0/b1"];
      if (kind === "merged") assert.ok(table.grid.flat().some((slot) => slot.covered));
      if (kind === "nested") assert.ok(Object.keys(state.tables).length > 1);
      if (kind === "picture") {
        assert.match(doc.renderPageSvg(0), /<image [^>]*data:image\/png/);
        assert.ok(
          Object.values(state.cells).some((c) =>
            c.content.some((b) => b.runs?.some((r) => r.marks.some((m) => m.kind === "image"))),
          ),
        );
      }
      if (kind === "typography")
        assert.ok(
          Object.values(doc.formIR().styles.characters).some(
            (c) => c.widthPct[0] < 100 || c.spacingPct[0] < 0,
          ),
        );
      const saved = doc.toHwpx();
      second = HwpDoc.open(saved);
      assert.deepEqual(snapshot(second), state, id);
      assert.deepEqual(second.formIR(), doc.formIR(), id);
      assert.deepEqual(layout(second), rendered, id);
      assert.deepEqual(inventory(saved), inventory(bytes), id);
      assert.deepEqual(unzipSync(saved), unzipSync(bytes), id);
    } finally {
      second?.free();
      doc.free();
    }
  }
  assert.equal(distinct.size, 20);
});

test("all 100 answers commit, match the target and survive a new HwpDoc with no unauthorized changes", () => {
  const { summary, rows } = replay(good);
  assert.deepEqual(
    rows.filter((r) => !r.pass),
    [],
  );
  for (const r of rows) {
    assert.equal(r.committed, true);
    assert.deepEqual(r.observations.initial, r.observations.preview);
    assert.notEqual(r.observations.committed.state_sha256, r.observations.initial.state_sha256);
    assert.deepEqual(r.observations.committed, r.observations.reopened);
  }
  assert.deepEqual(summary, {
    total: 100,
    passed: 100,
    position: 100,
    value: 100,
    both: 100,
    blocked: 0,
    first: {},
    unknown: [],
    problems: [],
    unauthorized_cases: 0,
    unauthorized_cells: 0,
    ok: true,
  });
});

test("six independent faults, including an observed wrong value and a blocked sibling", () => {
  const { summary, rows } = replay(read("negative.jsonl").toString(), faults);
  const row = (id) => rows.find((r) => r.case_id === id);
  assert.deepEqual(Object.fromEntries(rows.filter((r) => r.first).map((r) => [r.case_id, r.first])), {
    "F01-T1": "schema",
    "F08-T1": "target",
    "F02-T3": "target",
    "F03-T1": "structure",
    "F10-T3": "layout",
    "F17-T5": "reopen",
  });
  assert.equal(summary.passed, 94);
  assert.equal(summary.ok, false);
  assert.equal(summary.blocked, 1);
  assert.equal(summary.unauthorized_cases, 1);
  assert.equal(summary.unauthorized_cells, 1);
  assert.equal(row("F08-T1").blocked, true);
  assert.equal(row("F08-T1").committed, false);
  assert.deepEqual(row("F08-T1").observations.initial, row("F08-T1").observations.rejected);
  assert.equal(row("F02-T3").committed, true);
  assert.equal(row("F02-T3").position, true);
  assert.equal(row("F02-T3").value, false);
  assert.deepEqual(row("F02-T3").observations.reopened.delta.at(-1).paragraphs, [["3,501"]]);
  assert.equal(row("F02-T3").errors[0].code, "value_mismatch");
  assert.deepEqual(row("F03-T1").outside, ["s0/b1/r1c2"]);
  assert.equal(row("F03-T1").value, true);
  assert.equal(row("F10-T3").observations.committed.pages, 3);
  assert.equal(row("F10-T3").errors[0].code, "page_count");
  assert.ok(row("F17-T5").errors.some((e) => e.code === "lost_value"));
});

test("covered aliases resolve to the origin, invalid paths and guarded commands fail closed", () => {
  assert.equal(
    run("F06-T3", ([c]) => {
      c.row++;
      c.col++;
    }).pass,
    true,
  );
  assert.equal(
    run("F09-T1", ([c]) => {
      c.path[1].block = 2;
    }).first,
    "target",
  );
  assert.equal(
    run("F09-T1", ([c]) => {
      c.index = 2;
    }).first,
    "target",
  );
  assert.equal(run("F01-T2", ([c]) => c.precondition.expect.rows++).first, "target");
  assert.equal(run("F01-T1", ([c]) => c.precondition.revision++).first, "target");
  assert.equal(run("F01-T1", ([c]) => delete c.precondition).first, "target");
  assert.equal(run("F01-T5", ([c]) => (c.runs[0].text = "다른 ")).first, "target");
  assert.equal(run("F17-T5", ([c]) => delete c.runs[1].bold).first, "target");
  assert.equal(run("F01-T1", ([c]) => (c.runs[0].unexpected = true)).first, "schema");
  assert.equal(run("F01-T1", (b) => b.push({ intent: "DeleteBlock", section: 0, index: 1 })).blocked, true);
  for (const edit of [
    (b) => b.pop(),
    (b) => b.push(b[0]),
    (b) => b.push({ intent: "Unknown" }),
    ([, c]) => (c.precondition.expect.text = "0"),
  ]) {
    const r = run("F01-T3", edit);
    assert.equal(r.committed, false);
    assert.deepEqual(r.observations.rejected, r.observations.initial);
  }
});

test("missing, duplicate, malformed or mismatched recordings cannot shrink the denominator", () => {
  const { summary } = replay(
    [
      records[0],
      records[0],
      { ...records[1], request_sha256: "bad" },
      { ...records[2], finish_reason: "error" },
      { ...records[3], usage: null },
    ]
      .map((r) => JSON.stringify(r))
      .join("\n") + "\n{",
  );
  assert.equal(summary.total, 100);
  assert.equal(summary.unknown.length, 100);
  assert.equal(summary.unauthorized_cases, null);
  assert.equal(summary.unauthorized_cells, null);
  assert.equal(summary.ok, false);
  const bad = run("F01-T1", undefined, { saved: () => new Uint8Array() });
  assert.equal(bad.first, "reopen");
  assert.equal(bad.outside, null);
  assert.equal(bad.value, null);
});

test("an image byte change is attributed to its cell even with unchanged FormIR marks", () => {
  const r = run("F18-T1", undefined, {
    saved: (bytes) => {
      const parts = unzipSync(bytes);
      parts["BinData/shape.png"] = unzipSync(read("forms/F19.hwpx"))["BinData/shape.png"];
      return zipSync(parts, { level: 0 });
    },
  });
  assert.equal(r.first, "reopen");
  assert.deepEqual(r.outside, ["s0/b1/r1c3"]);
});
