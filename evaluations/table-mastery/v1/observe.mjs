import { DOMParser } from "@xmldom/xmldom";
import { unzipSync, strFromU8 } from "fflate";
import { sha } from "./generate.mjs";

export const normalize = (s) => s.normalize("NFC").replace(/\r\n?/g, "\n");
export function address(section, path) {
  return "s" + section + path.map((s) => `/b${s.block}/r${s.row}c${s.col}`).join("");
}

// Compare resolved formatting, including all script slots. ID allocation differs between
// live edits and saved XML. Keep nested tables separate so damage counts only the leaf.
export function snapshot(doc) {
  const { version, sections, styles } = doc.formIR("full");
  if (version !== 1) throw Error("unknown FormIR");
  const cells = {},
    tables = {};
  function visit({ cells: origins, ...table }) {
    tables[table.id] = table;
    for (const { row, col, blocks, formatRef, ...props } of origins) {
      const key = `${table.id}/r${row}c${col}`;
      const content = blocks.map((block) => {
        if (block.table) {
          visit(block.table);
          return { table: block.table.id };
        }
        const { styleRef, runs } = block.paragraph;
        return {
          style: styles.paragraphs[styleRef],
          runs: runs.map(({ styleRef, text, marks = [] }) => ({
            style: styles.characters[styleRef],
            text: normalize(text),
            marks,
          })),
        };
      });
      cells[key] = { ...props, format: styles.cells[formatRef], content };
    }
  }
  for (const section of sections) section.tables.forEach(visit);
  // Each authored section has a title paragraph and a table host. The package check
  // below additionally covers host properties and any extra body content.
  const body = sections.map(({ section, page }) => ({ section, page, title: doc.blockRuns(section, 0) }));
  return { body, tables, cells };
}

// Inventory every package part, including the XML outside tables, and attach binary
// digests to their owning cells. Only generated object/paragraph IDs are volatile.
// Whitespace *inside* hp:t is significant, including leading/trailing spaces.
export function inventory(bytes) {
  const parts = unzipSync(bytes);
  const cells = {},
    rest = {};
  function walk(node, scope) {
    const tag = node.tagName;
    const attrs = {};
    for (const a of Array.from(node.attributes)) {
      if (["hp:tbl", "hp:pic", "hp:p"].includes(tag) && ["id", "instid"].includes(a.name)) continue;
      attrs[a.name] = a.value;
    }
    if (tag === "hc:img") attrs.sha256 = sha(parts[`BinData/${attrs.binaryItemIDRef}.png`]);
    if (tag === "hp:tbl") scope += scope === "s0" ? "/b1" : "/b0";
    if (tag === "hp:tc") {
      const addr = Array.from(node.childNodes).find((c) => c.tagName === "hp:cellAddr");
      scope += `/r${addr.getAttribute("rowAddr")}c${addr.getAttribute("colAddr")}`;
      if (Object.hasOwn(cells, scope)) throw Error("duplicate XML cell " + scope);
    }
    const children = [];
    for (const c of Array.from(node.childNodes)) {
      if (c.nodeType === 1) children.push(walk(c, scope));
      else if (tag === "hp:t" || c.nodeValue?.trim()) children.push(normalize(c.nodeValue));
    }
    const tree = [tag, attrs, children];
    if (tag !== "hp:tc") return tree;
    cells[scope] = tree;
    return scope;
  }
  for (const [path, data] of Object.entries(parts)) {
    if (path !== "Contents/section0.xml") rest[path] = sha(data);
    else {
      const root = new DOMParser().parseFromString(strFromU8(data), "application/xml").documentElement;
      rest[path] = walk(root, "s0");
    }
  }
  if (!Object.keys(cells).length) throw Error("missing XML cells");
  return { rest, cells };
}

const compact = (text) => text.replace(/\s/g, "");
const digest = (obj) => sha(JSON.stringify(obj));

export function layout(doc) {
  const pages = doc.pageCount(),
    usage = doc.pageUsage();
  if (!pages || usage.length !== pages) throw Error("missing page geometry");
  const boxes = [],
    svg = [],
    glyphs = [],
    errors = [];
  for (let i = 0; i < pages; i++) {
    const page = doc.renderPageSvg(i);
    if (!page.startsWith("<svg") || !page.endsWith("</svg>")) throw Error("missing SVG");
    svg.push(sha(page));
    glyphs.push(Array.from(page.matchAll(/<text [^>]*>([^<]*)<\/text>/g), (m) => m[1]).join(""));
    const rects = doc.cellBoxes(i);
    if (!rects.length) errors.push("empty_page");
    if (usage[i].used_height > usage[i].body_height + 1e-6) errors.push("overflow");
    for (const [j, a] of rects.entries()) {
      if (a.w <= 0 || a.h <= 0) errors.push("empty_box");
      const parent = address(a.section, a.path.slice(0, -1));
      for (const b of rects.slice(0, j)) {
        if (address(b.section, b.path.slice(0, -1)) !== parent) continue;
        if (
          Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x) > 1e-6 &&
          Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y) > 1e-6
        )
          errors.push("overlap");
      }
    }
    boxes.push(rects);
  }
  const fits = doc.tableCellFits(0, 1);
  if (!fits?.length) throw Error("missing cell fits");
  for (const fit of fits.filter((c) => c.overflow)) {
    // tableCellFits measures the first fragment only. Require continuation boxes,
    // sufficient total height and every paragraph painted in order across the split.
    const slices = boxes.flat().filter((c) => c.path.length === 1 && c.row === fit.row && c.col === fit.col);
    const lines = slices[0]?.text.split("\n") ?? [];
    let cursor = 0;
    const ink = glyphs.join("");
    if (
      slices.length < 2 ||
      slices.reduce((sum, c) => sum + c.h, 0) < fit.content_height ||
      lines.length !== fit.lines ||
      !lines.every((line) => {
        const at = ink.indexOf(compact(line), cursor);
        cursor = at + compact(line).length;
        return at >= 0;
      })
    )
      errors.push("clipping");
  }
  const heading = (rows) =>
    rows
      .filter((c) => c.row === 0 && c.path.length === 1)
      .map((c) => compact(c.text))
      .join("");
  const header = heading(boxes[0]);
  const repeated =
    pages > 1 &&
    !!header &&
    boxes.every(
      (rows, i) =>
        heading(rows) === header && (i ? glyphs[i].startsWith(header) : glyphs[i].includes(header)),
    );
  const geometry = boxes.map((page) => page.map(({ text, ...box }) => box));
  return { pages, repeated, geometry: digest({ usage, geometry }), svg, errors: [...new Set(errors)] };
}
