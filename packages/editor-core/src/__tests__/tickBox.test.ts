import { describe, expect, it } from "vitest";
import { createEditorCore } from "../core";
import type { TickBox } from "../types";
import { MockAdapter } from "./mockAdapter";

const inCell: TickBox = {
  section: 0,
  block: 3,
  path: [{ block: 3, row: 1, col: 0 }],
  para: 2,
  checked: false,
  x: 100,
  y: 200,
  w: 13,
  h: 13,
};
const inBody: TickBox = {
  section: 0,
  block: 7,
  path: null,
  para: null,
  checked: true,
  x: 100,
  y: 400,
  w: 13,
  h: 13,
};

const open = async (box: TickBox | null) => {
  const adapter = Object.assign(new MockAdapter(), {
    tickBoxAt: async () => box,
  });
  const core = createEditorCore(adapter);
  await core.session.open(new Uint8Array([1]), "t.hwpx");
  return { adapter, core };
};

describe("toggleTickBoxAt", () => {
  it("turns the box under the click on or off at its own address, as one undo step", async () => {
    const cell = await open(inCell);
    expect(await cell.core.edit.toggleTickBoxAt(0, 105, 205)).toBe(true);
    expect(cell.adapter.applied).toEqual([
      {
        intent: "SetParagraphShape",
        section: 0,
        block: 3,
        path: inCell.path,
        para: 2,
        checked: true,
      },
    ]);
    expect(cell.core.session.undoDepth()).toBe(1);

    const body = await open(inBody);
    expect(await body.core.edit.toggleTickBoxAt(0, 105, 405)).toBe(true);
    expect(body.adapter.applied).toEqual([
      { intent: "SetParagraphShape", section: 0, block: 7, checked: false },
    ]);
  });

  it("leaves the click alone off a box, on a backend without them, and where the policy says no", async () => {
    const off = await open(null);
    expect(await off.core.edit.toggleTickBoxAt(0, 1, 1)).toBe(false);

    const old = createEditorCore(new MockAdapter());
    await old.session.open(new Uint8Array([1]), "t.hwpx");
    expect(await old.edit.toggleTickBoxAt(0, 105, 205)).toBe(false);

    const locked = await open(inCell);
    locked.core.session.setEditPolicy({
      editable: (t) => !(t.kind === "cell" && t.row === 1 && t.col === 0),
    });
    expect(await locked.core.edit.toggleTickBoxAt(0, 105, 205)).toBe(false);
    expect(locked.adapter.applied).toEqual([]);
  });
});
