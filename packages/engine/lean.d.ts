// @auto-hwp/engine/lean — HWPX-only build of the engine (no HWP5/rhwp reader): ~56% smaller wasm.
// Same API as the main entry; opening a binary .hwp (HWP5) is not supported. The default wasm URL is
// `pkg-lean/hwp_wasm_bg.wasm` of this package version (glue and wasm are one artifact).
// Note: re-exported constants/helpers (WASM_BYTES, defaultWasmUrl, defaultWorkerUrl) describe the MAIN build; use defaultLeanWasmUrl() from '@auto-hwp/engine/cdn' for the lean wasm.
export * from "./index";
export { default } from "./index";
