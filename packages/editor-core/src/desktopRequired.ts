/// Desktop-required `EngineAdapter` methods (issue #64 D0).
///
/// Not re-exported from `index.ts`: the list is a CI/contract artifact, not a runtime
/// dependency of HwpWorkspace. Import this file directly from tests.
///
/// This list is a SEPARATE axis from the `?` markers on `EngineAdapter` in `adapter.ts`.
/// `?` means "an arbitrary backend may omit this method" (HwpWorkspace then degrades).
/// "Desktop required" means the two shipping backends (`WasmAdapter` + `TauriAdapter`) MUST
/// implement it for the desktop/web pair that this repo ships. A method can stay optional
/// on the interface and still be desktop-required.
///
/// `setNormalize` / `normalizeActive` are **explicitly off** for desktop — not a silent omit.
/// Those two live only on `crates/hwp-wasm`'s `HwpDoc` state machine (`normalize_on` /
/// `ls_baseline` + auto-apply at open). `crates/hwp-viewer` has 0 references. Promoting them
/// into the shared core would change the CLI `layout-check` open path and can move the
/// 8==8 / 18==18 gates; that promotion is issue #65, not D0.
///
/// `registerFont` and `dispose` are required to EXIST on the desktop adapter but are
/// documented no-ops there (native font stack / session outlives the component). The
/// contract test allows those two empty bodies and rejects any other stub.
///
/// Exhaustive classification (issue #612): every method declared on `EngineAdapter` in
/// `adapter.ts` must belong to exactly one of four disjoint lists —
/// `DESKTOP_REQUIRED_METHODS`, `DESKTOP_EXPLICITLY_OFF`, `DESKTOP_UNSUPPORTED`, or
/// `DESKTOP_IMPLEMENTED_EXTRA` — enforced by `desktopParity.contract.test.ts`. Unsupported
/// options on required methods are tracked in `DESKTOP_UNSUPPORTED_OPTIONS`.

export const DESKTOP_EXPLICITLY_OFF = ["setNormalize", "normalizeActive"] as const;

export const DESKTOP_DOCUMENTED_NOOPS = ["registerFont", "dispose"] as const;

/** Optional `EngineAdapter` methods currently unsupported on desktop (issue #612).
 *  Each entry records code-verified facts from `packages/react/src/TauriAdapter.ts`,
 *  `crates/hwp-viewer/src/lib.rs` (`tauri::generate_handler![]`), and `crates/hwp-mcp/src/lib.rs`. */
export const DESKTOP_UNSUPPORTED = {
  cellBoxes:
    "Not implemented on TauriAdapter (packages/react/src/TauriAdapter.ts); no corresponding command is registered in crates/hwp-viewer/src/lib.rs generate_handler![] and no hwp_mcp::Intent variant exists. Support is deferred to the desktop redesign round.",
  applyIntents:
    "Not implemented on TauriAdapter (packages/react/src/TauriAdapter.ts); no batch-apply command is registered in crates/hwp-viewer/src/lib.rs generate_handler![] (apply_intent_json dispatches a single Intent) and no hwp_mcp::Intent variant exists. Support is deferred to the desktop redesign round.",
  tableCellFits:
    "Not implemented on TauriAdapter (packages/react/src/TauriAdapter.ts); no corresponding command is registered in crates/hwp-viewer/src/lib.rs generate_handler![] and no hwp_mcp::Intent variant exists. Support is deferred to the desktop redesign round.",
  paragraphShapes:
    "Not implemented on TauriAdapter (packages/react/src/TauriAdapter.ts); no corresponding command is registered in crates/hwp-viewer/src/lib.rs generate_handler![] and no hwp_mcp::Intent variant exists. Support is deferred to the desktop redesign round.",
  paragraphShapesPath:
    "Not implemented on TauriAdapter (packages/react/src/TauriAdapter.ts); no corresponding command is registered in crates/hwp-viewer/src/lib.rs generate_handler![] and no hwp_mcp::Intent variant exists. Support is deferred to the desktop redesign round.",
  tickBoxAt:
    "Not implemented on TauriAdapter (packages/react/src/TauriAdapter.ts); no corresponding command is registered in crates/hwp-viewer/src/lib.rs generate_handler![] and no hwp_mcp::Intent variant exists. Support is deferred to the desktop redesign round.",
  pageUsage:
    "Not implemented on TauriAdapter (packages/react/src/TauriAdapter.ts); no corresponding command is registered in crates/hwp-viewer/src/lib.rs generate_handler![] and no hwp_mcp::Intent variant exists. Support is deferred to the desktop redesign round.",
  setUndoLimits:
    "Not implemented on TauriAdapter (packages/react/src/TauriAdapter.ts); no corresponding command is registered in crates/hwp-viewer/src/lib.rs generate_handler![] and no hwp_mcp::Intent variant exists. Support is deferred to the desktop redesign round.",
  undoStats:
    "Not implemented on TauriAdapter (packages/react/src/TauriAdapter.ts); no corresponding command is registered in crates/hwp-viewer/src/lib.rs generate_handler![] and no hwp_mcp::Intent variant exists. Support is deferred to the desktop redesign round.",
} as const satisfies Record<string, string>;

/** `EngineAdapter` methods implemented on `TauriAdapter` (via `applyIntent` routing
 *  `ProposeIntents` / `CommitProposal`) that are not part of `DESKTOP_REQUIRED_METHODS`. */
export const DESKTOP_IMPLEMENTED_EXTRA = ["proposeIntents", "commitProposal"] as const;

/** Option fields accepted by `EngineAdapter` methods that `TauriAdapter` does not currently
 *  accept or forward (issue #612). */
export const DESKTOP_UNSUPPORTED_OPTIONS = {
  toHwpx: {
    hwpRowHeights:
      "TauriAdapter.toHwpx() takes no options parameter and invokes export_hwpx_bytes with no payload; crates/hwp-viewer/src/lib.rs export_hwpx_bytes accepts no export options and delegates directly to hwp_mcp::export_bytes. Support is deferred to the desktop redesign round.",
  },
} as const satisfies Record<string, Record<string, string>>;

/** Adapter methods whose TauriAdapter implementation is an `applyIntent` wrapper (not a
 *  dedicated `invoke` command). The contract test requires each name to exist as a variant
 *  of `hwp_mcp::Intent`. */
export const DESKTOP_INTENT_ROUTED_METHODS = {
  hitTestCellText: "HitTestCell",
  caretRectCell: "CaretRectCell",
  blockRunsPath: "BlockRunsPath",
  tableGrid: "TableGrid",
  docProfile: "DocProfile",
} as const;

export const DESKTOP_REQUIRED_METHODS = [
  "open",
  "pageCount",
  "pageSvg",
  "hitTest",
  "tableAt",
  "imageAt",
  "imageBbox",
  "tableCellAt",
  "blocksInRect",
  "tableColBoundaries",
  "tableRowBoundaries",
  "pageGeometry",
  "blockRuns",
  "blockRunsPath",
  "tableGrid",
  "hitTestText",
  "caretRect",
  "hitTestCellText",
  "caretRectCell",
  "find",
  "replace",
  "outline",
  "docProfile",
  "applyIntent",
  "undo",
  "redo",
  "registerFont",
  "hasFont",
  "exportPdf",
  "exportHtml",
  "toHwpx",
  "dispose",
] as const;

export type DesktopRequiredMethod = (typeof DESKTOP_REQUIRED_METHODS)[number];
export type DesktopExplicitlyOff = (typeof DESKTOP_EXPLICITLY_OFF)[number];
export type DesktopUnsupportedMethod = keyof typeof DESKTOP_UNSUPPORTED;
export type DesktopImplementedExtra = (typeof DESKTOP_IMPLEMENTED_EXTRA)[number];
