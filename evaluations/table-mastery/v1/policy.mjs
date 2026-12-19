import { extractJsonArray, validateResponse, STRUCTURAL_ALLOWED_INTENTS } from "@auto-hwp/ai-protocol";
import { address, normalize } from "./observe.mjs";

export function parse(raw) {
  const candidates = extractJsonArray(raw);
  const issues = [];
  const batch = validateResponse(candidates, {
    allowedIntents: STRUCTURAL_ALLOWED_INTENTS,
    onDrop: (reason) => issues.push(reason),
  });
  if (!Array.isArray(candidates) || !batch.length || candidates.length !== batch.length || issues.length)
    throw Error(issues.join(", ") || "invalid intent array");
  return batch;
}

function requireTarget(ok, reason) {
  if (!ok) throw Error(reason);
}

// Resolve every step against the current document. Never substitute a path from a task.
function resolve(state, cmd) {
  const { section, index, row, col } = cmd;
  const outer = `s${section}/b${index}`;
  if (cmd.intent === "TableAppendRow") {
    requireTarget(state.tables[outer], "not_table");
    return { key: outer, command: cmd };
  }
  requireTarget(cmd.intent === "SetTableCellRuns", "forbidden_intent");
  const input = cmd.path ?? [{ block: index, row, col }];
  requireTarget(
    input[0]?.block === index && input.at(-1).row === row && input.at(-1).col === col,
    "ambiguous_path",
  );
  const path = [];
  let key = "s" + section;
  for (const step of input) {
    const table = state.tables[key + "/b" + step.block];
    const slot = table?.grid[step.row]?.[step.col];
    requireTarget(slot, "missing_slot");
    const [row, col] = slot.covered ?? [step.row, step.col];
    path.push({ block: step.block, row, col });
    key = address(section, path);
    requireTarget(state.cells[key], "missing_origin");
  }
  const leaf = path.at(-1);
  return { key, command: { ...cmd, row: leaf.row, col: leaf.col, path } };
}

function checkGuard(doc, command) {
  const supplied = command.precondition;
  const { precondition: current } = doc.applyIntent({ intent: "InspectIntent", command });
  requireTarget(supplied?.revision === current.revision, "revision");
  for (const key of command.intent === "TableAppendRow" ? ["rows", "cols"] : ["text"])
    requireTarget(supplied.expect?.[key] === current.expect[key], "precondition_" + key);
  for (const [k, v] of Object.entries(supplied.expect ?? {}))
    requireTarget(v == null || current.expect[k] === v, "precondition_" + k);
  requireTarget(supplied.target_id == null || supplied.target_id === current.target_id, "target_id");
}

function checkRuns(doc, command, target) {
  const before = doc.blockRunsPath(command.section, command.path);
  const base = before[0];
  requireTarget(target.paragraph === 0 && before[target.run]?.text === target.before, "initial_text");
  requireTarget(command.runs.length === before.length, "run_count");
  for (const [i, run] of command.runs.entries()) {
    requireTarget(typeof run.text === "string" && !/[\r\n]/.test(run.text), "paragraph_change");
    requireTarget(i === target.run || run.text === before[i].text, "protected_run");
    // RunSpec inherits the first run's attributes, except color (black) and explicit highlight null.
    for (const k of Object.keys(before[i])) {
      if (k === "text") continue;
      const value =
        k === "highlight" && run[k] === null ? null : (run[k] ?? (k === "color" ? "#000000" : base[k]));
      requireTarget(value === before[i][k], "format_" + k);
    }
  }
  return normalize(command.runs[target.run].text) === normalize(target.after);
}

export const keyOf = (t) =>
  t.property === "append" ? `s${t.section}/b${t.block}` : address(t.section, t.path);

export function authorize(doc, state, task, batch) {
  const allowed = new Map(task.targets.map((t) => [keyOf(t), t]));
  const commands = [];
  let values = true;
  for (const item of batch) {
    const { key, command } = resolve(state, item);
    const target = allowed.get(key);
    requireTarget(target, "outside_or_duplicate");
    allowed.delete(key);
    checkGuard(doc, command);
    if (target.property === "text") {
      if (!checkRuns(doc, command, target)) values = false;
    } else {
      const table = state.tables[key];
      requireTarget(table.rows === target.before.rows && table.cols === target.before.cols, "initial_shape");
    }
    commands.push(command);
  }
  requireTarget(!allowed.size, "missing_target");
  return { commands, values };
}
