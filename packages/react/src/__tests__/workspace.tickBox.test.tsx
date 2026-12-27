import { fireEvent, render, waitFor } from "@testing-library/react";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { HwpWorkspace } from "../components/HwpWorkspace";
import type { CellHit, CellTextHit, TableBox, TickBox } from "../types";
import { MockAdapter } from "./mockAdapter";

const origRect = Element.prototype.getBoundingClientRect;
beforeAll(() => {
  Element.prototype.getBoundingClientRect = () =>
    ({
      left: 0,
      top: 0,
      right: 794,
      bottom: 1123,
      width: 794,
      height: 1123,
      x: 0,
      y: 0,
      toJSON() {},
    }) as DOMRect;
});
afterAll(() => {
  Element.prototype.getBoundingClientRect = origRect;
});

const doc = { bytes: new Uint8Array([1]), name: "t.hwpx" };
const table: TableBox = {
  section: 0,
  block: 1,
  x: 40,
  y: 60,
  w: 300,
  h: 120,
  rows: 1,
  cols: 2,
  first_row: 0,
};
const cell: CellHit = {
  section: 0,
  block: 1,
  row: 0,
  col: 0,
  rows: 1,
  cols: 2,
  text: "",
  x: 40,
  y: 60,
  w: 100,
  h: 40,
  nested: false,
};
const cellText: CellTextHit = {
  section: 0,
  block: 1,
  row: 0,
  col: 0,
  para: 0,
  offset: 0,
  para_len: 0,
  caret: { page: 0, x: 75, top: 62, height: 13 },
};
const box: TickBox = {
  section: 0,
  block: 1,
  path: [{ block: 1, row: 0, col: 0 }],
  para: 0,
  checked: false,
  x: 54,
  y: 62,
  w: 13,
  h: 13,
};

/** One box at x 54..67; it remembers whether it is on, as the engine does. */
const setup = async (props: { enableEditing?: boolean } = {}) => {
  const adapter = new MockAdapter({
    table,
    cell,
    cellText,
    cellCaret: cellText.caret,
    runs: [{ text: "" }],
    pages: 1,
  });
  const tickBoxAt = vi.fn(async (_page: number, x: number) => {
    const on =
      adapter.applied.filter((i) => i.intent === "SetParagraphShape").length %
        2 ===
      1;
    return x >= box.x && x <= box.x + box.w ? { ...box, checked: on } : null;
  });
  Object.assign(adapter, { tickBoxAt });
  const { container } = render(
    <HwpWorkspace
      adapter={adapter}
      document={doc}
      onAiRequest={async () => []}
      enableEditing
      {...props}
    />,
  );
  const sheet = await waitFor(() => {
    const el = container.querySelector('.hw-sheet[data-page="0"]');
    expect(el?.querySelector("svg")).toBeTruthy();
    return el as HTMLElement;
  });
  const click = (x: number, init: object = {}) => {
    fireEvent.pointerDown(sheet, {
      clientX: x,
      clientY: 68,
      button: 0,
      pointerId: 1,
      ...init,
    });
    fireEvent.pointerUp(sheet, {
      clientX: x,
      clientY: 68,
      button: 0,
      pointerId: 1,
      ...init,
    });
  };
  const ticks = () =>
    adapter.applied
      .filter((i) => i.intent === "SetParagraphShape")
      .map((i) => i.checked);
  return { container, click, ticks, tickBoxAt };
};

describe("HwpWorkspace tick box", () => {
  it("a click on the box turns it on, also as the first click on its table; the next click turns it off", async () => {
    const { container, click, ticks } = await setup();
    click(60);
    await waitFor(() => expect(ticks()).toEqual([true]));
    // The second click of a double click is the next click: it opens no editor.
    click(60);
    await waitFor(() => expect(ticks()).toEqual([true, false]));
    expect(
      container.querySelector('[data-testid="hw-inplace-editor"]'),
    ).toBeNull();
  });

  it("a click beside the box, or in a read-only view, changes nothing", async () => {
    const beside = await setup();
    beside.click(90);
    await waitFor(() => expect(beside.tickBoxAt).toHaveBeenCalled());
    expect(beside.ticks()).toEqual([]);

    const readOnly = await setup({ enableEditing: false });
    readOnly.click(60);
    await new Promise((r) => setTimeout(r, 50));
    expect(readOnly.ticks()).toEqual([]);
  });
});
