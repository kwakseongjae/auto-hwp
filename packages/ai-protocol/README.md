# @auto-hwp/ai-protocol

The **vendor-neutral, isomorphic** LLM protocol for auto-hwp chat-editing — the L2' of the
[SDK layers](../../docs/SDK-LAYERS.md). It is **types + pure transforms + validation only**: the doc-context
builder, the system prompt (generated from the [Rust Intent schema](../../docs/intent-v0.schema.json)), and the
request/response validators. The **server proxy and the browser client import the SAME module**, so the
wire contract can never drift between them.

> **Zero fetch. Zero LLM client. Zero keys.** Which model, which vendor, streaming or not — all the
> host's choice (R6). This package never talks to a network.

```ts
// ── server proxy (your key lives here) ──────────────────────────────
import { buildSystemPrompt, buildUserMessage, validateRequest, validateResponse } from "@auto-hwp/ai-protocol";

const check = validateRequest(await req.json());
if (!check.ok) return badRequest(check.error);

const text = await callYourModel({                 // ← YOUR vendor, YOUR key
  system: buildSystemPrompt(),                      // pass the same policy to validation
  user: buildUserMessage(check.value),              // R5 <document-content> fence applied here
});
return json({ intents: validateResponse(text, { onDrop: console.warn }) }); // policy + schema

// ── browser client (no key, no model) ───────────────────────────────
import { buildDocContext } from "@auto-hwp/ai-protocol";
const docContext = buildDocContext(meta, anchors); // the string POSTed to your proxy
```

## API

| Export | Role |
|--------|------|
| `EditRequest` / `EditResponse` / `Intent` / `Anchor` / `INTENT_VERSION` | the wire types (schema v0). |
| `buildDocContext(meta, anchors, { maxLen? })` | the doc-context string (header + anchor lines; anchor text is untrusted). |
| `buildUserMessage(req)` | the LLM user turn with the **R5 `<document-content>` fence**. |
| `buildSystemPrompt({ allowedIntents? })` | the generated Intent signatures and editing guidance. |
| `validateRequest(body, limits?)` | input guard (length/count caps). |
| `validateResponse(textOrArray, { allowedIntents?, onDrop? })` | parse LLM text → **policy + generated schema checks**. |
| `DEFAULT_ALLOWED_INTENTS` / `DEFAULT_LIMITS` | the frozen whitelist + caps. |

## Structural editing is opt-in

Both prompts and validation default to the original 19 commands. Use the same host-owned
policy at each boundary. Never take an allowlist from the model response.

```ts
import { STRUCTURAL_ALLOWED_INTENTS, buildAgentSystemPrompt, buildSystemPrompt, validateResponse } from "@auto-hwp/ai-protocol";

const policy = { allowedIntents: STRUCTURAL_ALLOWED_INTENTS };
const system = buildSystemPrompt(policy);
const agentSystem = buildAgentSystemPrompt(policy);
const edits = validateResponse(modelOutput, { ...policy, onDrop: console.warn });
```

The preset adds `TableDeleteRows`, `TableInsertCols`, `TableDeleteCols`, `SetTableRowHeights`,
`SetTableProps`, `SetParagraphShape`, `SetParagraphRuns`, `TableMergeCells` and `TableSplitCell`.
Use an explicit subset to permit fewer commands. Both prompts keep examples for the selected edits.
Hosts may also name any of the 37 Proposal v1 edits in `allowedIntents`. The nine outside both
presets are `ApplyEditScript`, `InsertText`, `DeleteBack`, `SetImageSize`, `SetRunCharFmt`,
`SplitParagraph`, `MergeParagraph`, `SetTableCellShade` and `DeleteNestedBlock`.
Unknown names and non-edit commands remain excluded. Supply node IDs and offsets from the editor.
Keep `intent_version` and `precondition` under host control. The validator accepts them even though
model signatures omit them. Optional properties with value `undefined` behave like omitted keys.
Require an explicit request for deletion. The host controls approval and target scope.
Validation drops invalid candidates individually. If a plan must stay together, reject the whole
response on any drop. The engine checks document-dependent constraints and optional
[preconditions](../../docs/INTENT-SCHEMA.md) before applying an edit.

## Bring your own vendor

The only host-specific glue is *the model call itself*. Everything before it (prompt + user message) and
after it (parse + whitelist) is here and shared. `apps/hwp-lab/src/app/api/hwp-edit/route.ts` is a
**documented reference proxy** (Anthropic) — copy it for any vendor.

## Develop

```bash
npm run build       # tsc → dist (JS + .d.ts)
npm run typecheck   # tsc --noEmit
npm test            # vitest (node env): context/prompt/validate — isomorphic
```
