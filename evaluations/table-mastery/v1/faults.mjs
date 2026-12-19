// Opt-in, test-only engine faults. A malformed response cannot simulate storage loss.
import { HwpDoc } from "./engine.mjs";
import { layout } from "./observe.mjs";

export function faults({ test_fault }) {
  switch (test_fault) {
    case "neighbor_style":
      return {
        afterCommit(doc) {
          doc.applyIntent({
            intent: "SetTableCellShade",
            section: 0,
            index: 1,
            sel: "cell",
            row: 1,
            col: 2,
            shade: "#FFCC00",
          });
        },
      };
    case "extra_page":
      return {
        layout(doc) {
          // Exercise a real three-page layout in isolation so the structure is intact.
          const copy = HwpDoc.open(doc.toHwpx());
          try {
            copy.applyIntent({
              intent: "SetPageMargins",
              section: 0,
              left_mm: 18,
              right_mm: 18,
              top_mm: 76,
              bottom_mm: 76,
            });
            return layout(copy);
          } finally {
            copy.free();
          }
        },
      };
    case "lost_on_reopen":
      return { saved: (_exported, original) => original };
    case undefined:
      return {};
    default:
      throw Error("unknown fault");
  }
}
