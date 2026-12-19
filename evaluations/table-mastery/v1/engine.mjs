import { readFileSync } from "node:fs";
import { HwpDoc, initEngineSync } from "@auto-hwp/engine";

initEngineSync({
  module: readFileSync(new URL(import.meta.resolve("@auto-hwp/engine/pkg/hwp_wasm_bg.wasm"))),
});
export { HwpDoc };
