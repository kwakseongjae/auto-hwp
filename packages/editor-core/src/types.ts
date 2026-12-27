/// Shared, framework-agnostic types for @auto-hwp/editor-core (SDK-LAYERS L2). These were previously in
/// @auto-hwp/react/src/types.ts; they are DOM-free model/geometry/edit shapes, so they DESCEND here and
/// @auto-hwp/react re-exports them verbatim (public API is unchanged for existing consumers).
///
/// Geometry types (BlockHit/TableBox/CellHit/Box) live in own-render PX space (= HWPUNIT/75). Edit types
/// (Intent/Anchor) address the MODEL in structure indices (section/block/row/col), NEVER pixels.

/** A structural block hit in own-render px space (mirrors @auto-hwp/engine BlockHit). null on a miss. */
export interface BlockHit {
  section: number;
  block: number;
  kind: "paragraph" | "table" | "image" | string;
  x: number;
  y: number;
  w: number;
  h: number;
  text: string;
  editable: boolean;
}

/** A placed table box for marking in own-render px space (mirrors @auto-hwp/engine TableBox). */
export interface TableBox {
  section: number;
  block: number;
  x: number;
  y: number;
  w: number;
  h: number;
  rows: number;
  cols: number;
  first_row: number;
  /** Descending path to this nested table's PARENT CELL. Empty/absent for a top-level table. */
  path?: CellAddr[];
  /** Block index of this table inside its parent cell; meaningful when `path` is non-empty. */
  self_block?: number;
}

/** An anchored image's placed box in own-render px space (mirrors @auto-hwp/engine ImageBox / hwp-session
 *  `ImageBoxDto`; issue 049). `x/y/w/h` is the image's OWN placed rectangle (NOT the paragraph band that
 *  holds it — the 8-handle overlay draws over exactly this box), and `(section, block)` is the model anchor
 *  the resize (`SetImageSize`) / move (`MoveImage`) Intents target. Field order matches the DTO verbatim so
 *  both backends pass it through untouched (043 homomorphic parity). null on a miss (018 null policy). */
export interface ImageBox {
  x: number;
  y: number;
  w: number;
  h: number;
  section: number;
  block: number;
}

/** One step of a descending CellPath (issue 064 Tier-2) — which cell of which table. `block` is a block
 *  index: at level 0 the top-level table's block index; at each deeper level the index of the nested
 *  `Block::Table` INSIDE the previous cell. `(row, col)` is that table's cell address. Mirrors
 *  @auto-hwp/engine `CellAddr` / hwp-session `CellAddrDto`. A length-1 path is exactly the flat
 *  `(section, block, row, col)` — 100% back-compat for a non-nested doc. */
export interface CellAddr {
  block: number;
  row: number;
  col: number;
}

/** One table cell placed on a page (#511) — an item of `EngineAdapter.cellBoxes(page)`. `block` is the outermost
 *  table's section block (like `CellHit`), `row`/`col` address the cell inside the table it belongs to (MODEL-GLOBAL,
 *  also on a split-table fragment), `path` is the full descending CellPath (length 1 for a top-level table), `text`
 *  the cell's plain text, and the box is own-render px. Mirrors `@auto-hwp/engine` `CellBoxItem`. */
export interface CellBoxItem {
  section: number;
  block: number;
  row: number;
  col: number;
  path: CellAddr[];
  text: string;
  /** #507 — editor paragraph segment → original block index in this cell (nested tables keep their
   *  place between paragraphs). Empty = no paragraph text target. Absent on older adapters. */
  paragraph_blocks?: number[];
  /** The cell holds something that is not paragraph text (a nested table, …) — empty `text` does not mean an empty cell. Absent on older engines. */
  objects?: boolean;
  x: number;
  y: number;
  w: number;
  h: number;
}

/** A table CELL hit for cell-level marking in own-render px space (mirrors @auto-hwp/engine CellHit; issue
 *  023). `row`/`col` are MODEL-GLOBAL — already global on a split-table fragment, so NEVER re-add
 *  `first_row` (§좌표계). For a NESTED cell they are the LEAF's (deepest) address; the full descent is in
 *  `path`. `text` is the cell's current plain text, used for the chip snippet label. */
export interface CellHit {
  section: number;
  block: number;
  row: number;
  col: number;
  rows: number;
  cols: number;
  text: string;
  x: number;
  y: number;
  w: number;
  h: number;
  /** True when the resolved LEAF cell itself holds a FURTHER nested table (issue 064). With Tier-2 a
   *  nested cell IS editable (via `path`), so this no longer gates the editor — it just says "this cell
   *  has another grid inside" (the deepest reachable level reads `false`). Optional for back-compat. */
  nested?: boolean;
  /** The DESCENDING CellPath to this (possibly nested) cell (issue 064 Tier-2). Level 0 = the top-level
   *  table cell; each deeper entry indexes the nested table inside the previous cell. A length-1 path
   *  equals the flat `(section, block, row, col)` (the leaf). Optional for back-compat with adapters/
   *  mocks that predate it (absent ⇒ treat as the length-1 `[{block, row, col}]`). */
  path?: CellAddr[];
}

/** An Intent (schema v0) — an internally-tagged object discriminated by `intent`. Kept loose here so
 *  the host AI callback can return any op the engine's `deserialize_intent` accepts (SetTableCell,
 *  ApplyContent, Replace, …). The adapter forwards it to the engine verbatim. */
export type Intent = { intent: string; [field: string]: unknown };

export interface AffectedAddress {
  section: number | null;
  block: number | null;
  row: number | null;
  col: number | null;
}

export interface ProposalCapabilities {
  intent_version: number;
  editable: boolean;
  hwpx_export: boolean;
  hwp_export: boolean;
  pdf_export: boolean;
}

export interface SemanticDiffEvidence {
  before_hash: string;
  after_hash: string;
  changed_addresses: AffectedAddress[];
  unchanged_blocks_checked: number;
  unexpected_changes: AffectedAddress[];
}

export interface LayoutEvidence {
  pages: number;
  lockstep_pages: number;
  lines: number;
  glyphs: number;
  blocks: number;
  tables: number;
  images: number;
}

export interface PageArtifactEvidence {
  page: number;
  before_svg_hash: string | null;
  after_svg_hash: string | null;
  before_svg_bytes: number;
  after_svg_bytes: number;
}

export interface PdfArtifactEvidence {
  before_hash: string;
  after_hash: string;
  before_bytes: number;
  after_bytes: number;
  before_pages: number;
  after_pages: number;
  before_stubbed_objects: number;
  after_stubbed_objects: number;
  diagnostic_codes: string[];
}

export interface VerificationReportV1 {
  verification_version: 1;
  semantic: SemanticDiffEvidence;
  before_layout: LayoutEvidence;
  after_layout: LayoutEvidence;
  affected_pages: number[];
  unaffected_pages_checked: number[];
  page_artifacts: PageArtifactEvidence[];
  pdf: PdfArtifactEvidence | null;
  structural_failures: string[];
  advisories: string[];
  commit_allowed: boolean;
  submission_ready: boolean;
}

/** Revision-bound Proposal v1 returned byte-for-byte-equivalently by wasm/Tauri/MCP. */
export interface ProposalV1 {
  proposal_version: 1;
  proposal_id: string;
  digest: string;
  session_id: string;
  document_id: string;
  base_revision: number;
  intents: Intent[];
  affected_addresses: AffectedAddress[];
  affected_pages: number[];
  capabilities: ProposalCapabilities;
  risks: string[];
  warnings: string[];
  verification: VerificationReportV1;
}

/** A STYLED text run (Intent schema v0 `RunSpec`, INTENT-SCHEMA §6.7) — the read shape `blockRuns`
 *  returns AND the write shape `SetTableCellRuns`/`SetParagraphRuns` accept, so a text edit round-trips
 *  through the SAME type (run-format preservation, issue 027 §함정). A multi-paragraph cell's paragraphs
 *  are joined by a bare `{ text: "\n" }` run. All style fields are optional: an unset field keeps the
 *  value of the text it replaces (#481), except `color` (black unless given); `highlight: null` clears. */
export interface RunSpec {
  text: string;
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
  size_pt?: number;
  color?: string;
  highlight?: string | null;
  font?: string;
}

/** Alignment and line spacing in the words the `SetParagraphShape` intent takes. */
export interface ParagraphShapeWords {
  /** The document's number for the whole shape, indents and borders included. Paragraphs made from one another (a
   *  split) keep it. Good until the document is closed. */
  shape: number;
  align: "left" | "center" | "right" | "justify" | "distribute" | "distribute_space";
  /** Percent; `null` for the other kinds (fixed, between lines, at least). */
  line_spacing_pct: number | null;
  /** Whether the paragraph's tick box is on; `null` when it has none. */
  checked: boolean | null;
}

/** The tick box (확인란 글머리표, ☐ → ☑) under a click: the address `SetParagraphShape` takes to turn it on or off
 *  and the mark's own-render px box. `path` + `para` name a paragraph of a table cell; both are `null` in the body. */
export interface TickBox {
  section: number;
  /** The paragraph, or the top-level table that holds it. */
  block: number;
  path: CellAddr[] | null;
  para: number | null;
  checked: boolean;
  x: number;
  y: number;
  w: number;
  h: number;
}

/** One paragraph's shape, as `paragraphShapes` reads it (#715). */
export interface ParagraphShape extends ParagraphShapeWords {
  /** Block number of the paragraph: in the section, or in its cell (the intent's `para`). */
  block: number;
  /** The shape before `SetParagraphShape` changed it; `null` while it is as the file made it. */
  original: ParagraphShapeWords | null;
  /** Line breaks inside the paragraph's own text — `blockRuns` joins paragraphs with the same "\n". */
  line_breaks: number;
}

/** One ACTIVE (uncovered) cell of a table's grid (issue 066) — its MODEL-GLOBAL `(row, col)` address +
 *  current plain text. Mirrors @auto-hwp/engine `GridCell` / hwp-session `GridCellDto`. */
export interface GridCell {
  row: number;
  col: number;
  text: string;
  /** #441 (engine 0.0.15+) — merge extent, cell background `#RRGGBB`, stored width (HWPUNIT). */
  row_span?: number;
  col_span?: number;
  fill?: string | null;
  width?: number | null;
}

/** The cell GRID of a marked table block (issue 066) — `rows`×`cols` plus every ACTIVE cell's address +
 *  text, the doc-context source that lets the chat model fill a table / target a label's value cell
 *  (the thin anchor-only context left it blind). Coordinates are the SAME `(row, col)` `SetTableCell`
 *  writes (`edit_target` inner table — 좌표계 정합). Mirrors @auto-hwp/engine `TableGrid` / hwp-session
 *  `TableGridDto` verbatim (both adapters pass it through untouched — 043 homomorphic parity). */
export interface TableGrid {
  section: number;
  block: number;
  rows: number;
  cols: number;
  cells: GridCell[];
  /** #441 (engine 0.0.15+) — per-column widths in HWPUNIT, empty when unknown. */
  col_widths?: number[];
}

/** One heading in the document outline (issue 046) — the left nav panel's item. `section`/`block` are the
 *  MODEL anchor (for a future jump-to-block); `level` is 1 (□/■ section label) or 2 (numbered section-band
 *  table); `text` is the heading label; `page` is the 0-based page it starts on (drives click-to-scroll +
 *  current-position highlight). Mirrors @auto-hwp/engine's `OutlineItem` / hwp-session `OutlineItem` verbatim
 *  (both adapters return this SAME shape — 043 homomorphic parity). */
export interface OutlineItem {
  section: number;
  block: number;
  level: number;
  text: string;
  page: number;
}

/** One detected heading for the document profile (issue 067) — the outline WITHOUT the page number (the
 *  profile is a pure model read; `[s/b]` anchors are the edit currency). Mirrors @auto-hwp/engine
 *  `ProfileHeading` / hwp-session `ProfileHeading` verbatim (043 homomorphic parity). */
export interface ProfileHeading {
  section: number;
  block: number;
  level: number;
  text: string;
}

/** One table's inventory line for the document profile (issue 067): model address + shape + first-row
 *  (header) cell texts. `(section, block)` are the SAME addresses `tableGrid`/`SetTableCell` target.
 *  Mirrors @auto-hwp/engine `ProfileTable` / hwp-session `ProfileTable` verbatim. */
export interface ProfileTable {
  section: number;
  block: number;
  rows: number;
  cols: number;
  header: string[];
}

/** The deterministic document profile (issue 067): title candidate + structure counts + headings + table
 *  inventory + a structure-preserving body excerpt — the chat doc-context's "what IS this document"
 *  grounding, computed by pure model walks (no typeset, ZERO LLM calls — U1's fix is plumbing, not AI).
 *  Counts include NESTED content (cell blocks). Mirrors @auto-hwp/engine `DocProfile` / hwp-session
 *  `DocProfileDto` verbatim (both adapters pass it through untouched — 043 homomorphic parity). */
export interface DocProfile {
  title: string | null;
  sections: number;
  paragraph_count: number;
  table_count: number;
  image_count: number;
  chart_count: number;
  equation_count: number;
  headings: ProfileHeading[];
  tables: ProfileTable[];
  /** #441 (engine 0.0.15+) — more top-level tables exist than `tables` lists (it stops at 20). */
  tables_truncated?: boolean;
  excerpt: string;
}

/** Page geometry in own-render PAGE px (= HWPUNIT/75) — the page box + printable-area margins, for the
 *  ruler (issue 027). Mirrors @auto-hwp/engine's `pageGeometry` / hwp-session `PageGeom`. */
export interface PageGeom {
  /** Page width (px). */ w: number;
  /** Page height (px). */ h: number;
  /** Left / top / right / bottom printable-area margins (px). */ ml: number;
  mt: number;
  mr: number;
  mb: number;
}

/** WYSIWYG GLYPH caret — the editable model target a click resolves to (engine `HitTest` intent, the
 *  rhwp glyph-box path). This is the CHARACTER-precise caret hit, DISTINCT from the own-render `BlockHit`
 *  (which is a block box with no char offset). `node`/`block` are `null` for a TABLE-CELL run OR a
 *  paragraph that carries no NodeId (an unedited binary `.hwp`): the caret GEOMETRY is available
 *  (`offset`/`section`/`para_ord`), but there is no editable text target in v1 — see docs/CARET-GAP.md
 *  for the measured extent of that gap on the benchmark corpus. `offset` is the caret position in
 *  PARAGRAPH chars (Unicode scalars); `section`/`para_ord` index the GEOMETRY side. Field names mirror
 *  the engine's wasm JSON verbatim (snake_case) so `WasmAdapter` forwards it untouched — `TauriAdapter`
 *  remaps the desktop command's camelCase into this shape. */
export interface HitResult {
  node: number | null;
  block: number | null;
  offset: number;
  section: number;
  para_ord: number;
  in_cell: boolean;
  /** Editable char length of the resolved paragraph (0 when unaddressed). The caller CLAMPS caret moves
   *  to `[0, para_len]`; `caretRect` clamps a PAST-END offset to the paragraph end and returns a rect
   *  (NOT null), so the UI must NEVER infer end-of-paragraph from a null rect (018 null policy). */
  para_len: number;
}

/** WYSIWYG GLYPH caret — a caret rectangle in own-render PAGE px (= HWPUNIT/75), the GEOMETRY half of
 *  the caret (engine `CaretRect` intent). If the view zooms the SVG, scale these by the same factor.
 *  A `caretRect` query resolves to `null` only when the target paragraph does NOT render on the queried
 *  page (query the page it does) — a valid-but-past-end offset is CLAMPED, never null. */
export interface CaretRect {
  x: number;
  top: number;
  height: number;
}

/** Cell-addressed caret rect (issue 053) — own-render PAGE px + the 0-based page the owning table
 *  fragment landed on (a split table draws a cell's text on the fragment that owns its top row).
 *  Geometry comes from the SAME own-render placement the visible SVG was drawn from, so the caret can
 *  never drift from the screen. Mirrors hwp-session's `CellCaretDto` verbatim (both backends). */
export interface CellCaretRect {
  page: number;
  x: number;
  top: number;
  height: number;
}

/** A click resolved to a TABLE-CELL text caret target (issue 053) — the cell-addressed twin of
 *  `HitResult`, closing its `in_cell → node:null` gap (docs/CARET-GAP.md). `row`/`col` are
 *  MODEL-GLOBAL. `para` is the paragraph ordinal in the EDITOR ("\n"-split) space — the same space
 *  `blockRuns` joins and `SetTableCellRuns` splits, so the joined-text offset used for a commit is
 *  exact (a forced line break inside a model paragraph is ALSO a boundary). `offset ∈ [0, para_len]`
 *  never counts a "\n". Mirrors hwp-session's `CellTextHitDto` verbatim (043 homomorphic parity). */
export interface CellTextHit {
  section: number;
  block: number;
  /** Flat leaf coords for a depth-1 hit. Omitted on a nested hit so consumers cannot plant
   *  outer-table (row, col) as the edit target (issue #48 R2). */
  row?: number;
  col?: number;
  para: number;
  offset: number;
  para_len: number;
  caret: CellCaretRect;
  /** Descending CellPath for a nested leaf. Omitted on depth-1 so the 053 JSON stays the
   *  six-field shape (issue #48 A2). */
  path?: CellAddr[];
}

/** A resolved TEXT caret position in the MODEL — the editable half of a glyph caret, derived from a
 *  `HitResult` via `hitResultToTextAnchor`. Unlike the pixel-space `HitResult`, this addresses the doc
 *  in STRUCTURE indices so an edit op (InsertText / DeleteBack) can target it. Only constructible when
 *  the hit resolved to an editable `node` (a body paragraph). CELL text is NOT addressable in v1 — the
 *  `cell` field is a RESERVED shape for the 042 follow-up (a cell-addressed CaretRect variant); v1
 *  always leaves it undefined. See docs/CARET-GAP.md for why. */
export interface TextAnchor {
  section: number;
  block: number;
  node: number;
  offset: number;
  /** The paragraph's editable char length — the clamp bound for caret moves (`0..paraLen`). */
  paraLen: number;
  /** RESERVED (042): the `(row, col)` of a cell-addressed anchor. Always undefined in v1. */
  cell?: { row: number; col: number };
}

/** The tagged result of applyIntent (mirrors @auto-hwp/engine Outcome). */
export type Outcome = { kind: string; [field: string]: unknown };

/** Metadata for an open document (mirrors @auto-hwp/engine's `opened` Outcome + a page count). */
export interface OpenResult {
  format: string;
  editable: boolean;
  sections: number;
  pages: number;
}

/** Result of a "레이아웃 정리" (layout normalization) toggle — see `EngineAdapter.setNormalize`. Tells
 *  the UI whether the document actually matched the lossy-conversion fingerprint (`applied`) and, if so,
 *  what spacing was recovered (`loosePct` → `targetPct`, e.g. 160 → 130) over how many paragraphs. When
 *  `on` is false this is the faithful state; `applied` is then false. */
export interface NormalizeReport {
  /** Whether normalization is now ON (the requested toggle state). */
  on: boolean;
  /** Whether the degraded fingerprint matched and spacing was actually pulled in (false = faithful/no-op). */
  applied: boolean;
  /** The inflated line-spacing % that dominated (e.g. 160), or 0 if none. */
  loosePct: number;
  /** The tight % it was recovered to (e.g. 130), or 0 if not applied. */
  targetPct: number;
  /** Paragraphs whose effective spacing changed. */
  paragraphsTouched: number;
  /** Total paragraphs in the document (denominator for `paragraphsTouched`). */
  total: number;
}

/** A structural edit ANCHOR the user marked (issue #009: cell/range/paragraph/table) that rides along
 *  with a chat prompt so the AI edits exactly that spot. Coordinates are STRUCTURE indices — NEVER
 *  pixels. `section`/`block` are the model anchor; `rows`/`cols` are inclusive GLOBAL bounds; `label`
 *  is the human-readable Korean chip text; `page` is the 0-based page for context; `text` is the
 *  marked cell/block's current text (fed to the AI callback as context). */
export interface Anchor {
  kind: "cell" | "range" | "paragraph" | "table";
  section: number;
  block: number;
  rows?: [number, number];
  cols?: [number, number];
  label: string;
  page: number;
  text?: string;
  /** DESCENDING CellPath. For a nested cell it reaches that cell; for a nested table it reaches the
   *  PARENT cell and `nestedBlock` names the table block inside it. Absent means a flat top-level target. */
  path?: CellAddr[];
  /** Block index of a selected nested table inside the parent cell addressed by `path`. */
  nestedBlock?: number;
}

/** The read-only document context handed to the host AI callback alongside the instruction + anchors,
 *  so a server-side model can ground its Intents without the package ever seeing the doc bytes or a
 *  key. `anchors` is the same array passed as the 2nd arg (duplicated for convenience). */
export interface DocContext {
  format: string;
  editable: boolean;
  sections: number;
  pages: number;
  anchors: Anchor[];
}

/** One web-search source CITATION (web grounding) — a display-only `{title, url}` pair the host surfaces
 *  on an assistant turn so the user can see WHERE a grounded answer came from. Structurally compatible with
 *  @auto-hwp/ai-protocol's `Citation` (the server proxy parses OpenRouter's `url_citation` annotations into
 *  this). Display data only — never fed back into an Intent (R5/R6 preserved). */
export interface Citation {
  url: string;
  title: string;
}

/** One chat ATTACHMENT (multimodal input) — an IMAGE (base64 `dataUrl`, sent to a vision model) or a
 *  reference DOCUMENT (extracted `text`, folded into the R5 fence as untrusted DATA). Attachments are
 *  CONTEXT, never a new Intent. Structurally compatible with @auto-hwp/ai-protocol's `Attachment` so a host
 *  forwards these straight to its proxy. `note`/`size` are UI-only hints (an unsupported-format message,
 *  the source byte size) — both optional and stripped by the chat before the request reaches the model. */
export interface Attachment {
  id: string;
  kind: "image" | "doc";
  name: string;
  mime: string;
  dataUrl?: string;
  text?: string;
  note?: string;
  size?: number;
}

/** One prior CHAT turn passed to the host as CONVERSATION MEMORY (agentic streaming). `role` is the OpenAI
 *  chat role; `text` is plain — a user turn is its prompt, an assistant turn is a COMPACT digest of what it
 *  proposed (never raw Intent JSON). Structurally compatible with @auto-hwp/ai-protocol's `ChatTurn` so a host
 *  forwards these straight to its proxy. Bounded by the chat (a small window) — context-window discipline. */
export interface ChatTurn {
  role: "user" | "assistant";
  text: string;
}

/** A single wire EVENT streamed from the host's agentic runner to the chat (THINKING TRANSPARENCY). A
 *  discriminated union on `type` — `status` (phase change), `thinking_delta` (a reasoning chunk),
 *  `tool_call` (the model invoked a tool, e.g. web_search), `tool_result` (a tool finished; carries source
 *  `citations` for web_search), `intents` (the TERMINAL validated Intent[]), and `error`. Structurally
 *  mirrors @auto-hwp/ai-protocol's `AgentEvent` so the SDK forwards these through without depending on that
 *  package. Untrusted DATA as far as the Intent whitelist is concerned — display only, never executed. */
export type AgentEvent =
  | { type: "status"; phase: "thinking" | "searching" | "composing" }
  | { type: "thinking_delta"; text: string }
  | { type: "tool_call"; tool: string; args: unknown }
  | { type: "tool_result"; tool: string; citations?: Citation[] }
  | { type: "intents"; intents: Intent[] }
  | { type: "error"; message: string };

/** OPTIONAL per-request knobs the CHAT surface passes to the host AI bridge (additive — the inline edit
 *  surface omits them, so existing 3-arg callers are unaffected). `onCitations` is a sink the host calls
 *  with any returned source citations so the chat can render them; `attachments` (multimodal) carries
 *  pasted/picked images + reference-doc text for THIS request. `onEvent` (agentic streaming) is a sink the
 *  host streams `AgentEvent`s to — when present the host takes the STREAMING path (a live thinking timeline)
 *  and STILL resolves the returned `Promise<Intent[]>` with the final intents, so the shared contract — used
 *  by BOTH the chat and the inline panel — is unchanged (the inline panel omits `onEvent` → single-shot).
 *  `history` is a BOUNDED window of prior chat turns folded into the model's context (conversation memory).
 *  `webSearch` is RETAINED for back-compat with the non-streaming path (the streaming agent decides search
 *  itself — the chat no longer sets this). Kept a callback + optional bag (NOT a return-type change). */
export interface AiRequestOptions {
  webSearch?: boolean;
  onCitations?: (citations: Citation[]) => void;
  attachments?: Attachment[];
  onEvent?: (ev: AgentEvent) => void;
  history?: ChatTurn[];
}

/** The host-supplied AI bridge (R6): the SDK NEVER calls an LLM or holds a key. Given the user's
 *  instruction, the marked anchors, and the doc context, the host (its own server) returns the Intents
 *  to preview → apply. Returning `[]` means "no change proposed". The optional `opts` (additive) carries
 *  the chat's web-search toggle + a citations sink — omit it (as the inline panel does) for the exact
 *  prior behavior. */
export type OnAiRequest = (
  instruction: string,
  anchors: Anchor[],
  docContext: DocContext,
  opts?: AiRequestOptions,
) => Promise<Intent[]>;

/** Per-op-kind metadata for the proposal preview CARD (010식). A pure Intent→card mapping used by the
 *  UI layer to render a human summary + target chip. Issue 051 adds two OPTIONAL fields (additive):
 *  `destructive` marks a card that REMOVES user content (DeleteBlock) — the UI must render it as a
 *  warning card and apply it only behind the explicit 적용 approval (never an auto-apply path); `detail`
 *  carries the target block's ORIGINAL text (fetched by `EditController.previewCards`) so the user sees
 *  exactly WHAT a delete would remove before approving. */
export interface IntentCard {
  kind: string;
  icon: string;
  label: string;
  summary: string;
  section: number | null;
  block: number | null;
  /** True for content-destroying intents (DeleteBlock) — explicit approval required (051). */
  destructive?: boolean;
  /** The target block's current text (원문), shown on a delete card (051). */
  detail?: string;
}

/** A rectangle in own-render PAGE px (the space the adapter's hit-test/table queries speak). */
export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** One find hit (issue 045) — mirrors the engine's `FindMatch` DTO (hwp-mcp `FindMatch` / the desktop
 *  `find_text` command / the wasm `{kind:"found"}` outcome). `node`/`start`/`len` are CHAR (Unicode-
 *  scalar) coordinates over the owning paragraph's concatenated run text — the SAME space `caretRect`
 *  reads, so a match resolves to on-page geometry through the existing caret query (no new engine
 *  arithmetic). `section`/`block` index the model for reading-order navigation. NOTE (engine scope):
 *  in the BODY, Find only surfaces NodeId-bearing SIMPLE paragraphs, so an unedited binary `.hwp` (no
 *  NodeIds) yields none there; HWPX (and edited docs) carry NodeIds and resolve both the match and its box.
 *  Text inside TABLES is found in every document (#692): such a match has a `path`, and `node` is 0. */
export interface FindMatch {
  node: number;
  start: number;
  len: number;
  section: number;
  block: number;
  /** The cell holding the match (#692) — the `CellPath` that `SetTableCellRuns` and the cell caret take
   *  (`path[0].block === block`). Absent for a body match. */
  path?: CellAddr[];
  /** Which line of that cell's text, in the editor ("\n"-split) space of `CellTextHit.para`; `start` counts
   *  from the line's first character. Absent for a body match. */
  para?: number;
}

/** Search options for `find`/`replace` (issue 045). Both default to false (case-insensitive, substring).
 *  Field names are the editor-core camelCase; each adapter maps them to its backend's key convention. */
export interface FindOptions {
  caseSensitive?: boolean;
  wholeWord?: boolean;
}

/** Replace options — `FindOptions` plus the replace scope (`all: true` = every match as ONE undo unit,
 *  `all: false` = the FIRST match in the document, matching the engine's `do_replace` contract). */
export interface FindReplaceOptions extends FindOptions {
  all: boolean;
}

/** The result of a replace (issue 045) — occurrences replaced + the live page count after re-flow
 *  (mirrors the desktop `replace_text` / wasm `{kind:"replaced"}` outcome). */
export interface ReplaceResult {
  replaced: number;
  pages: number;
  /** Matches left as they are because something visible (a picture, a check box, …) sits between their
   *  letters, or the text belongs to a text box in a cell (#692). Absent when there are none. */
  skipped?: number;
}

/** A LOCATED find match (issue 045): the page it renders on + its box in own-render PAGE px, resolved
 *  from the match's char coords via `caretRect` (the highlight overlay + scroll-to-match draw this).
 *  `null` entries in a located list mean geometry was unavailable (a backend without the caret query). */
export interface MatchBox {
  page: number;
  box: Box;
}

/** A visible MARK over a selected cell/range/table/paragraph on ONE page — the visual view of a
 *  selection item. `box` is own-render PAGE px; the UI scales it to screen px. */
export interface SelMark {
  page: number;
  box: Box;
  label: string;
  kind: "cell" | "range" | "paragraph" | "table" | "image" | string;
}

/** The in-progress marquee (rubber-band) rectangle, own-render PAGE px. `page`/`box` are the START page's
 *  slice (kept for the single-page fast path + back-compat). MULTI-PAGE marquee: when a drag spans more
 *  than one page, `boxes` carries EVERY intersected page's own slice (own-render PAGE px, keyed by page,
 *  START page included) — an overlay draws the slice whose `page` matches it. The React layer computes
 *  each page's sub-rect from that page's client rect + viewBox (the core stays DOM-free). `boxes` absent
 *  (or a single entry) = a plain single-page marquee. */
export interface SelMarquee {
  page: number;
  box: Box;
  /** Per-page sub-rects for a marquee that spans multiple pages (own-render PAGE px). Includes the START
   *  page. Absent → the marquee lives entirely on `page`/`box`. */
  boxes?: { page: number; box: Box }[];
}

/** One selected block = its structural Anchor (rides to the chat) + its visual Mark (drawn on the page).
 *  The selection array is the SINGLE source of truth (issue 021); anchors/marks are views of it. */
export interface Selection {
  anchor: Anchor;
  mark: SelMark;
}

/** A page-local pointer input to the SelectionModel — the DOM-FREE contract (SDK-LAYERS §함정). `x`/`y`
 *  are own-render PAGE px (the UI layer does the client-px → page-px conversion); `mod` folds ⌘/Ctrl.
 *  `client` (optional) carries the raw screen point so the drag threshold is measured zoom-independently
 *  — when omitted (pure node tests), the threshold falls back to page px. */
export interface PointerInput {
  page: number;
  x: number;
  y: number;
  mod: boolean;
  client?: { x: number; y: number };
}

/** Per-cell fit / overflow report of a placed table (#347) — mirrors @auto-hwp/engine `CellFit`. */
export interface CellFit {
  row: number;
  col: number;
  row_span: number;
  col_span: number;
  /** 0-based page of the fragment that draws the cell's text. */
  page: number;
  width: number;
  height: number;
  /** Box width minus the cell's horizontal inner margins (the text wrap width). */
  text_width: number;
  /** Height the content may use. */
  available_height: number;
  /** Laid-out height of the current content. */
  content_height: number;
  lines: number;
  line_advance: number;
  /** Lines of the first-paragraph style that fit in `available_height`. */
  line_capacity: number;
  /** Full-width characters per line at `text_width`. */
  chars_per_line: number;
  /** Exact-height row (`.hwp` stored-line table or user-resized `noAdjust="1"` row): this engine
   *  keeps the row height and does not draw the overflow. Unedited HWPX `noAdjust="1"` tables
   *  without stored lines grow as a floor (#613) and report `false`. */
  fixed: boolean;
  /** Exact-height table: content exceeds the available height (clipped). Declared-floor table: ink would
   *  reach past the placed box — normally `false` after layout because such rows grow (#613). */
  overflow: boolean;
}

/** Per-page body usage (#347), own-render px — mirrors @auto-hwp/engine `PageUsage`. */
export interface PageUsage {
  page: number;
  body_height: number;
  used_height: number;
}

/** `toHwpx` options — mirrors @auto-hwp/engine `HwpxExportOptions` (`hwpRowHeights` only affects
 *  tables that came from a binary `.hwp`). */
export interface HwpxExportOptions {
  hwpRowHeights?: "exact" | "auto";
}

/** Options for an atomic batch (#371 · #369). */
export interface BatchApplyOptions {
  /** Recorded on the batch's undo unit; a later batch with the same key may EXTEND that unit. */
  coalesceKey?: string;
  /** Allow extending the previous unit with the same key (default true when a key is given). */
  coalesce?: boolean;
}

/** Result of `EngineAdapter.applyIntents` (#371). */
export interface BatchApplyResult {
  applied: number;
  /** Page count after the batch's single reflow. */
  pages: number;
  /** The document changed (a new or extended undo unit exists). */
  changed: boolean;
  /** The batch extended the previous undo unit (same coalesce key) instead of adding one. */
  joined: boolean;
}

/** What the engine undo stack holds (#372). `bytes` is an estimate. */
export interface UndoStats {
  snapshots: number;
  bytes: number;
}
