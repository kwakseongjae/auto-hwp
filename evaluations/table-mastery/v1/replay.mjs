import { readFileSync } from "node:fs";
import { isDeepStrictEqual as equal } from "node:util";
import { fileURLToPath, pathToFileURL } from "node:url";
import { HwpDoc } from "./engine.mjs";
import { file, sha, requestHash } from "./generate.mjs";
import { form, reference } from "./forms.mjs";
import { hwpx } from "./hwpx.mjs";
import { layout, snapshot, inventory } from "./observe.mjs";
import { parse, authorize } from "./policy.mjs";
import { changed, compare, comparePackage } from "./compare.mjs";

const read = (path) => readFileSync(file(path), "utf8");
const gold = JSON.parse(read("renders.json"));
const forms = JSON.parse(read("manifest.json")).forms;
export const tasks = read("tasks.jsonl").trimEnd().split("\n").map(JSON.parse);
const source = (task) => {
  const entry = forms.find((f) => f.id === task.form);
  const bytes = readFileSync(file(entry.path));
  if (sha(bytes) !== entry.source_sha256 || entry.source_sha256 !== task.source_sha256)
    throw Error("source_sha256");
  return bytes;
};

function result(case_id) {
  return {
    case_id,
    position: null,
    value: null,
    both: null,
    committed: false,
    blocked: false,
    outside: null,
    unauthorized: null,
    first: null,
    errors: [],
    observations: {},
  };
}
function error(row, stage, code) {
  row.first ??= stage;
  if (!row.errors.some((e) => e.stage === stage && e.code === code)) row.errors.push({ stage, code });
}

function checkLayout(row, stage, observed, task, matchGlyphs) {
  const expected = gold[task.case_id];
  for (const issue of observed.errors) error(row, stage, issue);
  if (observed.pages !== task.layout.pages) error(row, stage, "page_count");
  if (task.layout.repeat && !observed.repeated) error(row, stage, "header");
  if (observed.geometry !== expected.geometry) error(row, stage, "geometry");
  if (matchGlyphs && !equal(observed.svg, expected.svg)) error(row, stage, "render");
}

function observe(row, name, state, render, before = state) {
  // Evidence is derived exclusively from the two engine snapshots, including wrong edits.
  const delta = changed(before.cells, state.cells).map((address) => ({
    address,
    paragraphs:
      state.cells[address]?.content.filter((b) => b.runs).map((b) => b.runs.map((r) => r.text)) ?? null,
  }));
  row.observations[name] = { state_sha256: sha(JSON.stringify(state)), delta, ...render };
}

// Hooks are explicit test dependencies, never obtained from an untrusted recording.
export function replayCase(task, record, hooks = {}) {
  const row = result(task.case_id),
    damage = new Set();
  let doc,
    reopened,
    before,
    stage = "structure",
    global = false,
    complete = false;
  function audit(diff, phase) {
    for (const key of diff.outside) damage.add(key);
    global ||= diff.global;
    if (diff.outside.length) error(row, phase, "protected_cells");
    if (diff.global) error(row, phase, "document_structure");
  }
  function unchanged(state) {
    const outside = changed(before.cells, state.cells);
    audit(
      { outside, global: !equal(before.body, state.body) || !equal(before.tables, state.tables) },
      "structure",
    );
    return equal(state, before);
  }
  try {
    const bytes = source(task);
    doc = HwpDoc.open(bytes);
    before = snapshot(doc);
    stage = "layout";
    const initial = layout(doc);
    observe(row, "initial", before, initial);
    if (!equal(initial, gold[task.form])) throw Error("initial_layout");
    stage = "schema";
    const batch = parse(record.raw);
    stage = "target";
    const { commands, values } = authorize(doc, before, task, batch);
    if (!values) error(row, "target", "value_mismatch");

    stage = "structure";
    const proposal = doc.applyIntent({ intent: "ProposeIntents", intents: commands });
    row.proposal = {
      base_revision: proposal.base_revision,
      allowed: proposal.verification.commit_allowed,
      layout: proposal.verification.after_layout,
      semantic: proposal.verification.semantic,
    };
    const preview = snapshot(doc);
    observe(row, "preview", preview, layout(doc), before);
    if (!unchanged(preview) || !equal(row.observations.initial, row.observations.preview))
      throw Error("preview_mutation");
    const verify = proposal.verification;
    if (proposal.kind !== "proposalV1" || !verify.commit_allowed || verify.semantic.unexpected_changes.length)
      throw Error("proposal_rejected");
    if (verify.after_layout.pages !== verify.after_layout.lockstep_pages) {
      stage = "layout";
      throw Error("lockstep");
    }
    const commit = doc.applyIntent({
      intent: "CommitProposal",
      proposal_id: proposal.proposal_id,
      expected_revision: proposal.base_revision,
    });
    if (commit.kind !== "committed") throw Error("commit_rejected");
    row.committed = true;
    hooks.afterCommit?.(doc);
    const live = snapshot(doc);
    const first = compare(before, live, task);
    audit(first, stage);
    if (!first.position) error(row, stage, "changed_addresses");
    if (values && !first.value) error(row, stage, "applied_value");
    stage = "layout";
    const placed = (hooks.layout ?? layout)(doc);
    observe(row, "committed", live, placed, before);
    checkLayout(row, stage, placed, task, first.value);

    stage = "reopen";
    const saved = doc.toHwpx();
    const input = hooks.saved?.(saved, bytes) ?? saved;
    row.export_sha256 = sha(saved);
    row.reopen_sha256 = sha(input);
    reopened = HwpDoc.open(input);
    const final = snapshot(reopened);
    const last = compare(before, final, task);
    audit(last, stage);
    if (!equal(live, final)) error(row, stage, "state_drift");
    if (first.value && !last.value) error(row, stage, "lost_value");
    row.position = first.position && last.position;
    row.value = last.value;
    row.both = row.position && row.value;
    const rendered = layout(reopened);
    observe(row, "reopened", final, rendered, before);
    if (!equal(placed, rendered)) error(row, stage, "layout_drift");
    checkLayout(row, stage, rendered, task, last.value);
    const ideal = reference(form(Number(task.form.slice(1))), task);
    const expected = inventory(hwpx(ideal));
    audit(comparePackage(expected, inventory(input), task, final), stage);
    complete = true;
  } catch (err) {
    error(row, stage, err.message ?? String(err));
    if (stage === "target") row.blocked = true;
    if (row.observations.initial && !row.committed && stage !== "layout") {
      try {
        const rejected = snapshot(doc);
        unchanged(rejected);
        observe(row, "rejected", rejected, layout(doc), before);
        row.position = row.value = row.both = false;
        complete = true;
      } catch (err) {
        error(row, "structure", "unobservable_rejection");
      }
    }
  } finally {
    reopened?.free();
    doc?.free();
  }
  if (complete || damage.size || global) {
    row.outside = complete ? [...damage].sort() : null;
    row.unauthorized = !!(damage.size || global);
  }
  row.pass = complete && !row.errors.length && row.both === true;
  return row;
}

function valid(record, task) {
  const count = (v) => Number.isSafeInteger(v) && v >= 0;
  return (
    record.request_sha256 === requestHash(task) &&
    typeof record.model === "string" &&
    record.model.trim() &&
    typeof record.raw === "string" &&
    record.finish_reason === "stop" &&
    count(record.usage?.input_tokens) &&
    count(record.usage?.output_tokens) &&
    Number.isFinite(record.cost_usd) &&
    record.cost_usd >= 0 &&
    !record.error
  );
}

export function replay(text, adapter) {
  if (tasks.length !== 100 || new Set(tasks.map((t) => t.case_id)).size !== 100) throw Error("invalid suite");
  const records = new Map(),
    problems = [],
    models = new Set();
  for (const [index, line] of text.trimEnd().split(/\r?\n/).entries()) {
    try {
      const r = JSON.parse(line);
      if (!tasks.some((t) => t.case_id === r.case_id)) problems.push("unknown line " + (index + 1));
      else if (records.has(r.case_id)) {
        records.set(r.case_id, null);
        problems.push("duplicate " + r.case_id);
      } else records.set(r.case_id, r);
    } catch {
      problems.push("invalid line " + (index + 1));
    }
  }
  const rows = tasks.map((t) => {
    const r = records.get(t.case_id);
    if (!r || !valid(r, t) || (r.test_fault && !adapter)) {
      const row = result(t.case_id);
      problems.push("missing or invalid " + t.case_id);
      error(row, "incomplete", "recording");
      row.pass = false;
      return row;
    }
    models.add(r.model);
    return replayCase(t, r, adapter?.(r));
  });
  if (models.size > 1) problems.push("mixed model identifiers");
  const count = (key) => rows.filter((r) => r[key] === true).length;
  const unknown = rows.filter((r) => r.outside === null).map((r) => r.case_id);
  const first = {};
  for (const row of rows) if (row.first) first[row.first] = (first[row.first] ?? 0) + 1;
  const summary = {
    total: 100,
    passed: count("pass"),
    position: count("position"),
    value: count("value"),
    both: count("both"),
    blocked: count("blocked"),
    first,
    unknown,
    problems,
    unauthorized_cases: unknown.length ? null : count("unauthorized"),
    unauthorized_cells: unknown.length ? null : rows.reduce((s, r) => s + r.outside.length, 0),
  };
  summary.ok =
    !problems.length && !unknown.length && summary.passed >= 95 && summary.unauthorized_cases === 0;
  return { summary, rows };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const input = process.argv.slice(2).find((a) => !a.startsWith("--"));
  const negative = process.argv.includes("--negative");
  if (input && negative) throw Error("fault injection is for the bundled negative fixture only");
  const report = negative
    ? replay(read("negative.jsonl"), (await import("./faults.mjs")).faults)
    : replay(input ? readFileSync(input, "utf8") : read("correct.jsonl"));
  // Keep the original safety gates independent of this suite's 95/100 accuracy threshold.
  const { loadSuite, evaluateSuite } = await import("../../../scripts/lib/ai-task-suite.mjs");
  const { manifest, records } = await loadSuite(fileURLToPath(file("../../../")));
  report.summary.legacy_safety = evaluateSuite(manifest, records).ok;
  report.summary.ok &&= report.summary.legacy_safety;
  console.log(JSON.stringify(process.argv.includes("--json") ? report : report.summary, null, 2));
  if (!report.summary.ok) process.exitCode = 1;
}
