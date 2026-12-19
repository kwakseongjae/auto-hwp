// Small OWPML writer for these synthetic forms only. No template or installed font.
import { zipSync, strToU8, zlibSync } from "fflate";
import { crc32 } from "node:zlib";

const xml = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>';
const ns = "http://www.hancom.co.kr/hwpml/2011";
const common = `xmlns:hc="${ns}/core" xmlns:hp="${ns}/paragraph"`;
const zero = 'left="0" right="0" top="0" bottom="0"';
const margin = 'left="200" right="200" top="100" bottom="100"';
const scripts = ["hangul", "latin", "hanja", "japanese", "other", "symbol", "user"];
const attrs = (v) => scripts.map((s) => `${s}="${v}"`).join(" ");

function header(ratio, spacing) {
  const chars = [0, 1, 2, 3]
    .map((id) => {
      const styled = id >= 2;
      return `<hh:charPr id="${id}" height="1000" textColor="#000000" shadeColor="none" borderFillIDRef="1">
      <hh:fontRef ${attrs(0)}/><hh:ratio ${attrs(styled ? ratio : 100)}/><hh:spacing ${attrs(styled ? spacing : 0)}/>
      <hh:relSz ${attrs(100)}/><hh:offset ${attrs(0)}/>${id % 2 ? "<hh:bold/>" : ""}<hh:underline type="NONE" shape="SOLID" color="#000000"/><hh:strikeout shape="NONE" color="#000000"/><hh:outline type="NONE"/>
    </hh:charPr>`;
    })
    .join("");
  const fonts = scripts
    .map(
      (s) =>
        `<hh:fontface lang="${s.toUpperCase()}" fontCnt="1"><hh:font id="0" face="Noto Sans CJK KR" type="TTF" isEmbedded="0"/></hh:fontface>`,
    )
    .join("");
  const edges = ["left", "right", "top", "bottom"]
    .map((s) => `<hh:${s}Border type="SOLID" width="0.12 mm" color="#304060"/>`)
    .join("");
  return `${xml}<hh:head xmlns:hh="${ns}/head" ${common} version="1.5" secCnt="1"><hh:refList>
    <hh:fontfaces itemCnt="7">${fonts}</hh:fontfaces>
    <hh:borderFills itemCnt="2"><hh:borderFill id="1"></hh:borderFill><hh:borderFill id="2">${edges}</hh:borderFill></hh:borderFills>
    <hh:charProperties itemCnt="4">${chars}</hh:charProperties>
    <hh:paraProperties itemCnt="1"><hh:paraPr id="0" tabPrIDRef="0"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:lineSpacing type="PERCENT" value="130" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties>
    <hh:styles itemCnt="1"><hh:style id="0" type="PARA" name="기본" paraPrIDRef="0" charPrIDRef="0" nextStyleIDRef="0"/></hh:styles>
    </hh:refList></hh:head>`;
}

// Original 24×24 RGB circle, diamond and square.
function png(n) {
  const uint = (v) => {
    const b = Buffer.alloc(4);
    b.writeUInt32BE(v);
    return b;
  };
  function chunk(type, data) {
    const body = Buffer.concat([Buffer.from(type), data]);
    return Buffer.concat([uint(data.length), body, uint(crc32(body))]);
  }
  const pixels = [];
  for (let y = -12; y < 12; y++) {
    pixels.push(0);
    for (let x = -12; x < 12; x++) {
      const ink = [
        x * x + y * y <= 100,
        Math.abs(x) + Math.abs(y) <= 10,
        Math.max(Math.abs(x), Math.abs(y)) <= 9,
      ];
      pixels.push(...(ink[n - 18] ? [35, 114, 152] : [255, 255, 255]));
    }
  }
  return Buffer.concat([
    Buffer.from("89504e470d0a1a0a", "hex"),
    chunk("IHDR", Buffer.concat([uint(24), uint(24), Buffer.from([8, 2, 0, 0, 0])])),
    chunk("IDAT", zlibSync(Uint8Array.from(pixels))),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

function position(w, h, table = false) {
  return `<hp:sz width="${w}" widthRelTo="ABSOLUTE" height="${h}" heightRelTo="ABSOLUTE" protect="0"/>
    <hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="${table ? "COLUMN" : "PARA"}" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin ${table ? 'left="283" right="283" top="283" bottom="283"' : zero}/>`;
}

function picture(id) {
  return `<hp:pic id="${id}" instid="${id}" numberingType="PICTURE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" zOrder="0" lock="0" dropcapstyle="None" href="" groupLevel="0" reverse="0">
    <hp:offset x="0" y="0"/><hp:orgSz width="1800" height="1800"/><hp:curSz width="1800" height="1800"/>
    <hp:flip horizontal="0" vertical="0"/><hp:rotationInfo angle="0" centerX="900" centerY="900" rotateimage="1"/>
    <hp:renderingInfo>${["trans", "sca", "rot"].map((k) => `<hc:${k}Matrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/>`).join("")}</hp:renderingInfo>
    <hc:img binaryItemIDRef="shape" bright="0" contrast="0" effect="REAL_PIC" alpha="0"/>
    <hp:imgRect><hc:pt0 x="0" y="0"/><hc:pt1 x="1800" y="0"/><hc:pt2 x="1800" y="1800"/><hc:pt3 x="0" y="1800"/></hp:imgRect>
    <hp:imgClip left="0" right="1800" top="0" bottom="1800"/><hp:inMargin ${zero}/><hp:imgDim dimwidth="1800" dimheight="1800"/><hp:effects/>${position(1800, 1800)}</hp:pic>`;
}

export function hwpx({ n, title, table, ratio, spacing }) {
  let id = 100;
  const p = (runs) =>
    `<hp:p id="${id++}" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0">${runs}</hp:p>`;
  const run = (text, style = 0, object = "") =>
    `<hp:run charPrIDRef="${style}">${object}<hp:t>${text}</hp:t></hp:run>`;
  function grid({ rows, widths, heights }) {
    const sum = (a) => a.reduce((x, y) => x + y, 0);
    const body = rows
      .map((cells, r) => {
        const row = cells
          .map((cell, c) => {
            if (!cell) return "";
            const { rs = 1, cs = 1, runs, inner, image, paragraphs } = cell;
            const content = paragraphs
              ? paragraphs.map((s) => p(run(s))).join("")
              : p(
                  inner
                    ? run("", 0, grid(inner))
                    : image
                      ? run("", 0, picture(id++))
                      : runs.map(({ text, style }) => run(text, style)).join(""),
                );
            return `<hp:tc name="" header="${Number(r === 0)}" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="2">
          <hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">${content}</hp:subList>
          <hp:cellAddr colAddr="${c}" rowAddr="${r}"/><hp:cellSpan colSpan="${cs}" rowSpan="${rs}"/>
          <hp:cellSz width="${sum(widths.slice(c, c + cs))}" height="${sum(heights.slice(r, r + rs))}"/><hp:cellMargin ${margin}/></hp:tc>`;
          })
          .join("");
        return `<hp:tr>${row}</hp:tr>`;
      })
      .join("");
    return `<hp:tbl id="${id++}" zOrder="0" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="CELL" repeatHeader="1" rowCnt="${rows.length}" colCnt="${widths.length}" cellSpacing="0" borderFillIDRef="2" noAdjust="1">
      ${position(sum(widths), sum(heights), true)}<hp:inMargin ${margin}/>${body}</hp:tbl>`;
  }
  const page = `<hp:secPr><hp:pagePr landscape="WIDELY" width="59528" height="84188"><hp:margin left="5000" right="5000" top="5000" bottom="5000" header="0" footer="0" gutter="0"/></hp:pagePr></hp:secPr>`;
  const section = `${xml}<hs:sec xmlns:hs="${ns}/section" ${common}>${p(run(title, 1, page))}${p(run("", 0, grid(table)))}</hs:sec>`;
  const manifest = `${xml}<opf:package xmlns:opf="http://www.idpf.org/2007/opf/" version="3.0"><opf:manifest>
    <opf:item id="header" href="Contents/header.xml" media-type="application/xml"/>
    <opf:item id="section0" href="Contents/section0.xml" media-type="application/xml"/>
    ${n >= 18 ? '<opf:item id="shape" href="BinData/shape.png" media-type="image/png" isEmbeded="1"/>' : ""}
    </opf:manifest><opf:spine><opf:itemref idref="header" linear="yes"/><opf:itemref idref="section0" linear="yes"/></opf:spine></opf:package>`;
  const files = {
    mimetype: [strToU8("application/hwp+zip"), { level: 0 }],
    "version.xml": strToU8(
      `${xml}<hv:HCFVersion xmlns:hv="${ns}/version" targetApplication="WORDPROCESSOR" major="5" minor="1" micro="0" buildNumber="1" os="1" xmlVersion="1.5" application="synthetic" appVersion="1"/>`,
    ),
    "META-INF/container.xml": strToU8(
      `${xml}<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="Contents/content.hpf" media-type="application/hwpml-package+xml"/></rootfiles></container>`,
    ),
    "Contents/content.hpf": strToU8(manifest),
    "Contents/header.xml": strToU8(header(ratio, spacing)),
    "Contents/section0.xml": strToU8(section),
  };
  if (n >= 18) files["BinData/shape.png"] = png(n);
  return Buffer.from(zipSync(files, { mtime: new Date(2001, 0, 1, 12), level: 6 }));
}
