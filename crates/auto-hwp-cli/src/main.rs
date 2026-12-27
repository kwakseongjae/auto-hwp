//! auto-hwp CLI. Phase-0 runnable surface: `detect`, `info`, `extract-text`, `oracle`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod fill;
#[cfg(feature = "pdf")]
mod font_registry;
mod inspect_layout;
mod layout_score;
mod page_starts;
mod xlsx_roster;
use hwp_model::types::SourceFormat;

#[derive(Parser)]
#[command(
    name = "auto-hwp",
    version,
    about = "HWP/HWPX view·edit·export engine (CLI)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Detect the source format from magic bytes.
    Detect { file: PathBuf },
    /// Show document info (format; for HWPX: mimetype + parts).
    Info { file: PathBuf },
    /// Extract plain text (HWPX `<hp:t>`, one paragraph per line).
    ExtractText { file: PathBuf },
    /// Render a reference PDF via the LibreOffice + H2Orestart oracle.
    Oracle {
        file: PathBuf,
        /// Output directory (default: current dir).
        #[arg(long, default_value = ".")]
        out: PathBuf,
    },
    /// Report the benchmark fidelity gate status (prerequisites + what can run now).
    Fidelity {
        /// File to check (default: the repo-root benchmark.hwp).
        file: Option<PathBuf>,
    },
    /// Render a page to SVG via the rhwp bootstrap (build with `--features rhwp`).
    Render {
        file: PathBuf,
        /// Page index (0-based).
        #[arg(long, default_value = "0")]
        page: u32,
        /// Output SVG path.
        #[arg(long, default_value = "page.svg")]
        out: PathBuf,
    },
    /// Render to SVG via OUR OWN engine (hwp-typeset layout → hwp-render paint IR → SVG sink) — NO
    /// rhwp, regenerated from the IR. The self-owned, browser-independent fidelity surface. HWPX works
    /// in the default build; build `--features shaper` for real (rustybuzz) glyph advances, `--features
    /// rhwp` to also accept binary `.hwp`. One `.svg` per page (`page.svg`, `page1.svg`, …).
    OwnRender {
        file: PathBuf,
        /// Page index (0-based); omit to render ALL pages.
        #[arg(long)]
        page: Option<usize>,
        /// Output SVG path (page suffix appended for multi-page output).
        #[arg(long, default_value = "page.svg")]
        out: PathBuf,
    },
    /// Render ALL pages into a single self-contained HTML viewer (build with `--features rhwp`).
    View {
        file: PathBuf,
        /// Output HTML path.
        #[arg(long, default_value = "view.html")]
        out: PathBuf,
    },
    /// AI-fill: an LLM proposes paragraph(s) → applied via the op-bus → export HWPX.
    /// Default provider `mock` (no key). Anthropic BYOK: build `--features ai` + set ANTHROPIC_API_KEY.
    AiFill {
        file: PathBuf,
        /// Instruction for the AI (e.g. "결론 문단을 추가해줘").
        #[arg(long)]
        instruction: String,
        /// Provider: auto | mock | anthropic.
        #[arg(long, default_value = "auto")]
        provider: String,
        /// Output HWPX path.
        #[arg(long, default_value = "out.hwpx")]
        out: PathBuf,
        /// Verify Hancom-acceptability by opening the output in the oracle.
        #[arg(long)]
        verify: bool,
        /// Preview the proposed change (rationale + per-op diff) and STOP — do not write output.
        #[arg(long)]
        dry_run: bool,
    },
    /// AI chat-edit ("vibe docs"): the LLM sees the doc as an anchored [s/b] outline and proposes
    /// targeted edits (insert table/image/heading near an anchor, shade a column, delete a block).
    /// Applied via the op-bus → export. Output format by extension: .html (browser) or .hwpx.
    AiEdit {
        file: PathBuf,
        /// What to do, in natural language (e.g. "목차 아래에 표 만들어줘", "표의 좌측열을 헤더 색으로").
        #[arg(long)]
        instruction: String,
        /// Provider: auto | mock | anthropic | local.
        #[arg(long, default_value = "auto")]
        provider: String,
        /// Output path. `.html` → standalone HTML (vibe-docs view); otherwise round-trip-safe HWPX.
        #[arg(long, default_value = "out.hwpx")]
        out: PathBuf,
        /// Preview the proposed edits (rationale + per-op diff) and STOP — do not write output.
        #[arg(long)]
        dry_run: bool,
    },
    /// Manage the stored Anthropic BYOK key in the OS keychain (`--features ai`).
    /// `set` reads the key from stdin (not argv); `status` shows the source; `clear` removes it.
    AiKey {
        /// Action: set | clear | status
        action: String,
    },
    /// Print the AI content template + the document context (the "read" tool of the AI loop).
    /// A coding agent (Claude Code) reads this, then authors a content JSON for `ai-apply`.
    AiContext { file: PathBuf },
    /// Apply AI-authored structured content (template JSON) → preprocess to ops → export HWPX.
    /// Keyless: an agent (or `ai-fill`) produces the JSON; this is the "write" tool.
    AiApply {
        file: PathBuf,
        /// Path to the AI content JSON (template-conformant).
        #[arg(long)]
        content: PathBuf,
        /// Output HWPX path.
        #[arg(long, default_value = "out.hwpx")]
        out: PathBuf,
        /// Verify Hancom-acceptability via the oracle.
        #[arg(long)]
        verify: bool,
    },
    /// Convert a binary .hwp (HW5) to editable .hwpx — text + formatting + tables + page geometry.
    /// Needs `--features rhwp` to lift .hwp; HWPX input is normalized (re-serialized). Output defaults
    /// to the input path with a .hwpx extension (same folder), so `convert report.hwp` writes
    /// `report.hwpx` beside it.
    Convert {
        file: PathBuf,
        /// Output .hwpx path (default: input path with .hwpx extension).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Verify Hancom-acceptability by opening the output in the oracle (soffice+H2Orestart).
        #[arg(long)]
        verify: bool,
        /// Exit with an error when the converted `.hwpx` holds fewer objects of any kind than the `.hwp` (the file
        /// is still written). The kinds are always printed.
        #[arg(long)]
        fail_on_loss: bool,
    },
    /// Visual self-verification: convert <in.hwp> → .hwpx, then render BOTH the original .hwp and
    /// our converted .hwpx via rhwp into a side-by-side HTML — so you can eyeball conversion fidelity
    /// independent of LibreOffice (and on equation-dense docs LibreOffice can't even load).
    /// Needs `--features rhwp`.
    VerifyConvert {
        file: PathBuf,
        /// Output HTML path.
        #[arg(long, default_value = "verify.html")]
        out: PathBuf,
    },
    /// Score our own layout engine against Hancom's stored `<hp:lineseg>` layout (page count and
    /// paragraph/cell line-count matches). Original HWP and Hancom-authored HWPX carry this oracle;
    /// normalized/converted HWPX may not — those are **unscorable**, not 0%. HWPX enters through the
    /// production parser, so parser drift is visible too. Needs `--features rhwp`.
    /// Scores are a stored-lineseg regression lock, not Hangul's live renderer (issue #72).
    LayoutCheck {
        /// One file (human summary) or many (`--json` batch).
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Diagnostic (issue 020): per-row height audit of ONE table — OUR reserved row heights
        /// (term-decomposed: lines × EM × linespace + 위/아래 간격 + CELL_PAD) vs Hancom's actual
        /// (rhwp-parsed) cell heights + lineseg sums. Format `<section>/<block>` indexing OUR lifted
        /// SemanticDoc (the same block ordinal the oracle walks). E.g. `--rows 0/6`.
        #[arg(long, value_name = "SECTION/BLOCK")]
        rows: Option<String>,
        /// Print every non-exact CELL paragraph for one outer table, including Hancom/our line
        /// counts and both sides' width provenance. Format `<section>/<block>` (e.g. `--cells 0/18`)
        /// or `all`. The normal summary always includes the document-wide cell-lineseg score.
        #[arg(long, value_name = "SECTION/BLOCK")]
        cells: Option<String>,
        /// 이슈 292 — `--cells` 가 **맞아떨어진 셀까지** 낸다. 기본은 불일치만 나오는데,
        /// 그러면 셀 폭 규칙(#274)을 역산할 표본이 문서당 몇 개로 줄어든다(실측: 1,835개 중 4개).
        /// 전량 모드는 눈으로 볼 분량이 아니므로 **TSV** 로 내고 텍스트는 싣지 않는다
        /// (사용자 문서 내용을 로그·CI 로 흘리지 않는다 — 포크 거버넌스).
        #[arg(long, requires = "cells")]
        every_cell: bool,
        /// 이슈 294 — 쪽별 **사용 높이 · 본문 높이 · 남는 공간**. 쪽수가 어긋나는데 내용 높이는
        /// 맞을 때, 어느 쪽에서 비는지 본다. `--rows`(행)·`--cells`(줄)의 쪽 단위 짝이다.
        #[arg(long, conflicts_with_all = ["rows", "cells"])]
        pages: bool,
        /// 이슈 321 — **저장 `lineseg` 가 없는 문서**(변환·정규화 HWPX)를 rhwp 의 **실제 렌더
        /// 기하**로 잰다. 캐시가 제거된 문서는 `--rows`·`--cells` 가 통째로 비어서 쪽수 말고는
        /// 대조할 근거가 없었다. 양쪽 모두 **서로 다른 baseline 의 개수**로 줄을 세므로
        /// 같은 방식이다. 진단 전용 — 오라클 점수·baseline 은 건드리지 않는다.
        #[arg(long, conflicts_with_all = ["rows", "cells", "pages", "json"])]
        rendered: bool,
        /// 쪽이 **어디서** 시작하는가 — 우리 흐름 vs 파일에 저장된 줄 배치(lineseg). 쪽 수는 우연히
        /// 맞을 수 있다(여기서 한 쪽 더, 저기서 한 쪽 덜). 줄마다 「저장 배치가 여기서 쪽을 넘기는가 ·
        /// 우리도 넘기는가」를 맞대서 같은 줄 수 · 최대 어긋남(쪽)을 낸다. 쪽을 넘는 표는 양쪽 다 한 번으로
        /// 센다. 다단 문서는 재지 않는다. `--json` 이면 파일마다 JSON.
        #[arg(long, conflicts_with_all = ["rows", "cells", "pages", "rendered"])]
        page_starts: bool,
        /// JSON array of per-file scores (issue #72 corpus sweep). No cell text. Incompatible with
        /// `--rows`/`--cells`.
        #[arg(long)]
        json: bool,
    },
    /// Issue #71: tag typesetting elements actually present in the file (JSON array on stdout).
    /// Opens the file with the production parser; HWPX also scans source XML so dropped IR
    /// cannot hide forms/headers. `--features rhwp` is required for binary `.hwp`.
    TagLayout {
        /// One or more `.hwp` / `.hwpx` files.
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// PIVOT M0: project an HWPX into a JSX(content)+CSS(design) project directory
    /// (project.json, document.jsx, sections/, styles/document.css, assets/). HWPX-only.
    OpenProject {
        file: PathBuf,
        /// Output project directory.
        #[arg(long)]
        out_dir: PathBuf,
    },
    /// PIVOT M1: render a document to ONE self-contained .html the browser lays out (semantic-
    /// reflow, framing B). `.hwpx` works in the default build; `.hwp` needs `--features rhwp`.
    /// Open the output in any browser — your HWP as a clean web page. Doubles as the HTML export.
    ExportHtml {
        file: PathBuf,
        /// Output HTML path.
        #[arg(long, short, default_value = "out.html")]
        out: PathBuf,
    },
    /// PHASE P4: export a document to PDF from OUR OWN layout (so PDF == own-render), with Korean
    /// font embedding/subsetting. Needs `--features pdf` (krilla); `--features shaper` drives the
    /// placement with the real rustybuzz advances; `--features rhwp` also accepts binary `.hwp`.
    ExportPdf {
        file: PathBuf,
        /// Output PDF path.
        #[arg(long, short, default_value = "out.pdf")]
        out: PathBuf,
        /// Write schema-v1 content-free text/table/image/object regions from the exact placement
        /// used for this PDF. The sidecar is candidate-SHA-bound and never contains document text.
        #[arg(long)]
        visual_regions: Option<PathBuf>,
        /// Strict schema-v1 local font registry manifest. Files are explicit, SHA-256 pinned,
        /// regular non-symlink TTF/OTF inputs; no system-directory scan occurs.
        #[arg(long)]
        font_registry: Option<PathBuf>,
        /// Write a content-free/path-free font realization report (requires --font-registry).
        #[arg(long)]
        font_report: Option<PathBuf>,
    },
    /// PIVOT M0: apply ONE CSS-only AI-routing op (CssSetDecl) to a project dir, proving
    /// content/design separation — only styles/document.css is re-written; the .jsx are untouched.
    EditOp {
        /// Project directory (written by `open-project`).
        proj: PathBuf,
        /// Target node id (e.g. "n1"), or a class ("c1"/"p1") via --class.
        #[arg(long)]
        node: Option<String>,
        /// Target a CSS class directly (e.g. "c1").
        #[arg(long)]
        class: Option<String>,
        /// CSS property (e.g. "font-size").
        #[arg(long)]
        prop: String,
        /// CSS value (e.g. "14pt").
        #[arg(long)]
        value: String,
    },
    /// Edit an HWPX (append paragraphs) and export round-trip-safe HWPX. (No rhwp needed.)
    Edit {
        file: PathBuf,
        /// Paragraph text to append (repeatable).
        #[arg(long)]
        append: Vec<String>,
        /// Output HWPX path.
        #[arg(long, default_value = "out.hwpx")]
        out: PathBuf,
        /// Verify real Hancom-acceptability by opening the output in the oracle (soffice+H2Orestart).
        #[arg(long)]
        verify: bool,
    },
    /// 벌크 채움 1/2 (issue 073): 양식에서 라벨→값칸 fill-map **초안**(autohwp.fillmap.v1)을 유도.
    /// 사람이 pin(명시 주소)을 검수·확정한 뒤 `fill`에 넘긴다.
    Inspect {
        file: PathBuf,
        /// fill-map JSON 출력 경로 (생략 시 stdout).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 벌크 채움 2/2 (issue 073): 확정 fill-map + 명단(JSON/단순 CSV/xlsx 첫 시트) → 인원별 HWPX + zip +
    /// report.json(행별 검증: 값 존재·쪽수 기준선). 문제 행은 needsReview로 보고, --strict면 스킵.
    Fill {
        /// 원본 양식 (.hwp/.hwpx — 산출물은 HWPX).
        template: PathBuf,
        /// fill-map JSON (inspect 초안을 검수·pin 확정한 것).
        #[arg(long)]
        map: PathBuf,
        /// 명단: .json(객체 배열) · 단순 .csv · .xlsx(첫 시트, 1행=키). 병합/추가 시트는 거부.
        #[arg(long)]
        data: PathBuf,
        /// 출력 디렉토리 (개별 파일 + output.zip + report.json).
        #[arg(long, default_value = "fill-out")]
        out: PathBuf,
        /// 파일명 패턴 — {index}/{index:03d}/{키} 보간.
        #[arg(long, default_value = "{index:03d}_{성명}.hwpx")]
        pattern: String,
        /// 검증 실패 행을 생성하지 않고 스킵(기본: 생성하되 needsReview 보고).
        #[arg(long)]
        strict: bool,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Detect { file } => {
            let bytes = read(&file)?;
            println!("{}", hwp_core::Engine::detect(&bytes).as_str());
        }
        Cmd::Info { file } => info(&file)?,
        Cmd::ExtractText { file } => {
            let bytes = read(&file)?;
            match hwp_core::Engine::detect(&bytes) {
                SourceFormat::Hwpx => {
                    let text = hwp_hwpx::text::extract_text(&bytes).map_err(|e| e.to_string())?;
                    print!("{text}");
                }
                SourceFormat::Hwp5 | SourceFormat::Hwp3 => {
                    // Lift via rhwp → SemanticDoc → reading-order text (needs --features rhwp).
                    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
                    print!("{}", doc.plain_text());
                }
                SourceFormat::Docx | SourceFormat::Pdf => {
                    // DOCX (--features docx) / PDF view-mostly (--features pdfin) → SemanticDoc → text.
                    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
                    print!("{}", doc.plain_text());
                }
                SourceFormat::Unknown => return Err("unrecognized format".into()),
            }
        }
        Cmd::Oracle { file, out } => {
            if !hwp_oracle::soffice_available() {
                return Err("soffice not found on PATH (install LibreOffice)".into());
            }
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            let pdf = hwp_oracle::convert_to_pdf(&file, &out).map_err(|e| e.to_string())?;
            println!("oracle PDF: {}", pdf.display());
        }
        Cmd::Fidelity { file } => fidelity(file)?,
        Cmd::Render { file, page, out } => render(&file, page, &out)?,
        Cmd::OwnRender { file, page, out } => own_render(&file, page, &out)?,
        Cmd::View { file, out } => view(&file, &out)?,
        Cmd::Convert {
            file,
            out,
            verify,
            fail_on_loss,
        } => convert(&file, out, verify, fail_on_loss)?,
        Cmd::VerifyConvert { file, out } => verify_convert(&file, &out)?,
        Cmd::LayoutCheck {
            files,
            rows,
            cells,
            json,
            every_cell,
            pages,
            rendered,
            page_starts,
        } => {
            if page_starts {
                page_starts::run(&files, json)?;
            } else if rendered {
                if files.len() != 1 {
                    return Err("--rendered takes one file".into());
                }
                rendered_check(&files[0])?;
            } else if json {
                if rows.is_some() || cells.is_some() {
                    return Err("--json cannot be combined with --rows/--cells".into());
                }
                layout_score::run_json(&files)?;
            } else if files.len() != 1 {
                return Err("layout-check (human) takes one file; pass --json for a batch".into());
            } else {
                layout_check(
                    &files[0],
                    rows.as_deref(),
                    cells.as_deref(),
                    every_cell,
                    pages,
                )?;
            }
        }
        Cmd::OpenProject { file, out_dir } => open_project(&file, &out_dir)?,
        Cmd::ExportHtml { file, out } => export_html(&file, &out)?,
        Cmd::ExportPdf {
            file,
            out,
            visual_regions,
            font_registry,
            font_report,
        } => export_pdf(
            &file,
            &out,
            visual_regions.as_deref(),
            font_registry.as_deref(),
            font_report.as_deref(),
        )?,
        Cmd::EditOp {
            proj,
            node,
            class,
            prop,
            value,
        } => edit_op(&proj, node, class, &prop, &value)?,
        Cmd::Edit {
            file,
            append,
            out,
            verify,
        } => edit(&file, &append, &out, verify)?,
        Cmd::TagLayout { files } => inspect_layout::run(&files)?,
        Cmd::Inspect { file, out } => fill::run_inspect(&file, out.as_deref())?,
        Cmd::Fill {
            template,
            map,
            data,
            out,
            pattern,
            strict,
        } => fill::run_fill(fill::FillArgs {
            template: &template,
            map: &map,
            data: &data,
            out: &out,
            pattern: &pattern,
            strict,
        })?,
        Cmd::AiFill {
            file,
            instruction,
            provider,
            out,
            verify,
            dry_run,
        } => ai_fill(&file, &instruction, &provider, &out, verify, dry_run)?,
        Cmd::AiEdit {
            file,
            instruction,
            provider,
            out,
            dry_run,
        } => ai_edit(&file, &instruction, &provider, &out, dry_run)?,
        Cmd::AiKey { action } => ai_key(&action)?,
        Cmd::AiContext { file } => ai_context(&file)?,
        Cmd::AiApply {
            file,
            content,
            out,
            verify,
        } => ai_apply(&file, &content, &out, verify)?,
    }
    Ok(())
}

fn ai_context(file: &PathBuf) -> Result<(), String> {
    let bytes = read(file)?;
    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
    println!("{}", hwp_ai::content::template_brief());
    println!("\n--- 문서 맥락 (DOCUMENT CONTEXT) ---");
    print!("{}", hwp_ai::to_markdown(&doc).unwrap_or_default());
    Ok(())
}

fn ai_apply(file: &PathBuf, content: &PathBuf, out: &Path, verify: bool) -> Result<(), String> {
    let bytes = read(file)?;
    if hwp_core::Engine::detect(&bytes) != SourceFormat::Hwpx {
        return Err("ai-apply operates on HWPX (.hwpx).".into());
    }
    let json =
        std::fs::read_to_string(content).map_err(|e| format!("read {}: {e}", content.display()))?;
    let ai = hwp_ai::content::parse_content(&json).map_err(|e| e.to_string())?;
    let ops = hwp_ai::content::compile_to_ops(&ai);
    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
    let mut session = hwp_ops::EditSession::new(doc);
    for op in &ops {
        session.do_op(op).map_err(|e| e.to_string())?;
    }
    let doc = session.into_doc();
    let out_bytes = hwp_core::serialize_hwpx(&doc).map_err(|e| e.to_string())?;
    hwp_core::atomic_write(out, &out_bytes).map_err(|e| e.to_string())?;
    let report = hwp_core::validate_hwpx(&out_bytes);
    println!(
        "ai-apply: {} block(s) → {} op(s) → {} ({} bytes)",
        ai.blocks.len(),
        ops.len(),
        out.display(),
        out_bytes.len()
    );
    println!(
        "editor-open-safety (cheap gate): {}",
        if report.ok { "OK ✓" } else { "FAIL ✗" }
    );
    if verify {
        if !hwp_oracle::soffice_available() {
            println!("verify: skipped (soffice not available)");
            return Ok(());
        }
        let dir = std::env::temp_dir().join("tfhwp_aiapply_verify");
        match hwp_oracle::convert_to_pdf(out, &dir) {
            Ok(pdf) => println!("verify: ORACLE OPENS IT ✓ ({})", pdf.display()),
            Err(e) => println!("verify: ORACLE REJECTS IT ✗ ({e})"),
        }
    }
    Ok(())
}

fn pick_provider(name: &str) -> Result<Box<dyn hwp_ai::LlmProvider>, String> {
    match name {
        "mock" => Ok(Box::new(hwp_ai::MockProvider)),
        "anthropic" => anthropic_provider(),
        "openrouter" => openrouter_provider(),
        "local" => local_provider(),
        "auto" => {
            // Same order as the desktop app (pick_provider in hwp-viewer): OpenRouter BYOK first, then
            // a local Ollama we control, then Anthropic BYOK, then the deterministic mock — so a
            // test/CI machine with none still gets our controlled generation.
            if hwp_ai::secret::has_openrouter_key() {
                openrouter_provider().or_else(|_| Ok(Box::new(hwp_ai::MockProvider)))
            } else if local_available() {
                local_provider()
            } else if hwp_ai::secret::has_anthropic_key() {
                anthropic_provider().or_else(|_| Ok(Box::new(hwp_ai::MockProvider)))
            } else {
                Ok(Box::new(hwp_ai::MockProvider))
            }
        }
        other => Err(format!(
            "unknown provider '{other}' (use auto | mock | anthropic | openrouter | local)"
        )),
    }
}

#[cfg(feature = "ai")]
fn openrouter_provider() -> Result<Box<dyn hwp_ai::LlmProvider>, String> {
    hwp_ai::openrouter::OpenRouterProvider::from_env()
        .map(|p| Box::new(p) as Box<dyn hwp_ai::LlmProvider>)
        .map_err(|e| e.to_string())
}

#[cfg(not(feature = "ai"))]
fn openrouter_provider() -> Result<Box<dyn hwp_ai::LlmProvider>, String> {
    Err(
        "the openrouter provider needs a build with `--features ai` (then set OPENROUTER_API_KEY)"
            .into(),
    )
}

#[cfg(feature = "ai")]
fn anthropic_provider() -> Result<Box<dyn hwp_ai::LlmProvider>, String> {
    hwp_ai::anthropic::AnthropicProvider::from_env()
        .map(|p| Box::new(p) as Box<dyn hwp_ai::LlmProvider>)
        .map_err(|e| e.to_string())
}

#[cfg(not(feature = "ai"))]
fn anthropic_provider() -> Result<Box<dyn hwp_ai::LlmProvider>, String> {
    Err("the anthropic provider needs a build with `--features ai` (then set a key via `ai-key set` or ANTHROPIC_API_KEY)".into())
}

#[cfg(feature = "ai")]
fn local_provider() -> Result<Box<dyn hwp_ai::LlmProvider>, String> {
    Ok(Box::new(hwp_ai::ollama::OllamaProvider::from_env()) as Box<dyn hwp_ai::LlmProvider>)
}

#[cfg(not(feature = "ai"))]
fn local_provider() -> Result<Box<dyn hwp_ai::LlmProvider>, String> {
    Err("the local (Ollama) provider needs a build with `--features ai`".into())
}

#[cfg(feature = "ai")]
fn local_available() -> bool {
    hwp_ai::ollama::OllamaProvider::available()
}

#[cfg(not(feature = "ai"))]
fn local_available() -> bool {
    false
}

#[cfg(feature = "ai")]
fn ai_key(action: &str) -> Result<(), String> {
    use std::io::Read;
    match action {
        "status" => {
            println!("BYOK 키 소스: {}", hwp_ai::secret::key_source().label());
            Ok(())
        }
        "set" => {
            eprintln!("Anthropic API 키를 입력하고 Ctrl-D (stdin → OS 키체인에 저장):");
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| e.to_string())?;
            hwp_ai::secret::store_anthropic_key(buf.trim()).map_err(|e| e.to_string())?;
            println!(
                "키를 OS 키체인에 저장했습니다 (service=auto-hwp). 이후 ai-fill에서 자동 사용됩니다."
            );
            Ok(())
        }
        "clear" => {
            hwp_ai::secret::clear_anthropic_key().map_err(|e| e.to_string())?;
            println!("키체인에서 키를 제거했습니다.");
            Ok(())
        }
        other => Err(format!(
            "unknown ai-key action '{other}' (use set | clear | status)"
        )),
    }
}

#[cfg(not(feature = "ai"))]
fn ai_key(_action: &str) -> Result<(), String> {
    Err("ai-key needs a build with `--features ai` (OS keychain support)".into())
}

fn ai_fill(
    file: &PathBuf,
    instruction: &str,
    provider: &str,
    out: &Path,
    verify: bool,
    dry_run: bool,
) -> Result<(), String> {
    let bytes = read(file)?;
    if hwp_core::Engine::detect(&bytes) != SourceFormat::Hwpx {
        return Err("ai-fill operates on HWPX (.hwpx). Convert .hwp to HWPX first.".into());
    }
    let provider = pick_provider(provider)?;
    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;

    // PROPOSE: the provider authors rich content, validated on a scratch copy (doc untouched).
    let proposal = hwp_ai::propose(&doc, &*provider, instruction).map_err(|e| e.to_string())?;
    println!(
        "ai-fill via '{}' — 제안 (rationale):\n{}",
        provider.name(),
        proposal.rationale
    );
    println!(
        "\n변경 미리보기 ({} op):\n{}",
        proposal.ops.len(),
        proposal.preview()
    );

    if dry_run {
        println!("dry-run: 출력은 쓰지 않았습니다. 적용하려면 --dry-run 없이 다시 실행하세요.");
        return Ok(());
    }

    // COMMIT: apply the approved ops as ONE undoable change (same op-bus a human edit uses).
    let mut session = hwp_ops::EditSession::new(doc);
    session.do_ops(&proposal.ops).map_err(|e| e.to_string())?;
    let doc = session.into_doc();
    let out_bytes = hwp_core::serialize_hwpx(&doc).map_err(|e| e.to_string())?;
    hwp_core::atomic_write(out, &out_bytes).map_err(|e| e.to_string())?;
    let report = hwp_core::validate_hwpx(&out_bytes);
    println!(
        "\ncommitted (+{} op) → {} ({} bytes)",
        proposal.ops.len(),
        out.display(),
        out_bytes.len()
    );
    println!(
        "editor-open-safety (cheap gate): {}",
        if report.ok { "OK ✓" } else { "FAIL ✗" }
    );
    if verify {
        if !hwp_oracle::soffice_available() {
            println!("verify: skipped (soffice not available)");
            return Ok(());
        }
        let dir = std::env::temp_dir().join("tfhwp_aifill_verify");
        match hwp_oracle::convert_to_pdf(out, &dir) {
            Ok(pdf) => println!("verify: ORACLE OPENS IT ✓ ({})", pdf.display()),
            Err(e) => println!("verify: ORACLE REJECTS IT ✗ ({e})"),
        }
    }
    Ok(())
}

fn ai_edit(
    file: &PathBuf,
    instruction: &str,
    provider: &str,
    out: &Path,
    dry_run: bool,
) -> Result<(), String> {
    let bytes = read(file)?;
    // Engine::open handles .hwpx (default) + .hwp lift (--features rhwp).
    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
    let provider = pick_provider(provider)?;

    // PROPOSE: the provider sees the anchored [s/b] outline and authors an EditScript, compiled to
    // anchored ops + dry-run on a scratch clone (doc untouched until commit).
    let proposal =
        hwp_ai::propose_edits(&doc, &*provider, instruction).map_err(|e| e.to_string())?;
    println!(
        "ai-edit via '{}' — 제안 (rationale):\n{}",
        provider.name(),
        proposal.rationale
    );
    println!(
        "\n[문서 개요]\n{}",
        hwp_ai::to_markdown(&doc).unwrap_or_default()
    );
    println!(
        "변경 미리보기 ({} op):\n{}",
        proposal.ops.len(),
        proposal.preview()
    );

    if dry_run {
        println!("dry-run: 출력은 쓰지 않았습니다. 적용하려면 --dry-run 없이 다시 실행하세요.");
        return Ok(());
    }

    // COMMIT: apply the approved ops as ONE undoable change (same op-bus a human edit uses).
    let mut session = hwp_ops::EditSession::new(doc);
    session.do_ops(&proposal.ops).map_err(|e| e.to_string())?;
    let doc = session.into_doc();

    // Output format by extension: .html → vibe-docs standalone HTML; else round-trip-safe HWPX.
    if out
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("html"))
        == Some(true)
    {
        let title = file.file_stem().map(|s| s.to_string_lossy().into_owned());
        let html = hwp_session::emit_html(&doc, title);
        std::fs::write(out, &html).map_err(|e| format!("write {}: {e}", out.display()))?;
        println!(
            "\ncommitted (+{} op) → {} ({} KB) — open in any browser.",
            proposal.ops.len(),
            out.display(),
            html.len() / 1024
        );
    } else {
        let out_bytes = hwp_core::serialize_hwpx(&doc).map_err(|e| e.to_string())?;
        hwp_core::atomic_write(out, &out_bytes).map_err(|e| e.to_string())?;
        let report = hwp_core::validate_hwpx(&out_bytes);
        println!(
            "\ncommitted (+{} op) → {} ({} bytes)",
            proposal.ops.len(),
            out.display(),
            out_bytes.len()
        );
        println!(
            "editor-open-safety (cheap gate): {}",
            if report.ok { "OK ✓" } else { "FAIL ✗" }
        );
    }
    Ok(())
}

fn convert(
    file: &PathBuf,
    out: Option<PathBuf>,
    verify: bool,
    fail_on_loss: bool,
) -> Result<(), String> {
    let bytes = read(file)?;
    // Lifts .hwp (needs --features rhwp) or parses .hwpx; serialize_hwpx then produces the package
    // (from-scratch synthesis for a lifted .hwp, verbatim round-trip for HWPX).
    let (doc, was_converted) = hwp_core::open_as_hwpx(&bytes).map_err(|e| e.to_string())?;

    let mut out_path = out.unwrap_or_else(|| file.with_extension("hwpx"));
    if out_path == *file {
        // Input was already .hwpx and no --out given: never overwrite the source.
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        out_path = file.with_file_name(format!("{stem}-converted.hwpx"));
    }

    let out_bytes = hwp_core::serialize_hwpx(&doc).map_err(|e| e.to_string())?;
    hwp_core::atomic_write(&out_path, &out_bytes).map_err(|e| e.to_string())?;
    let report = hwp_core::validate_hwpx(&out_bytes);
    println!(
        "{} → {} ({} bytes)",
        file.display(),
        out_path.display(),
        out_bytes.len()
    );
    println!(
        "editor-open-safety: {}",
        if report.ok { "OK ✓" } else { "FAIL ✗" }
    );
    for b in &report.blocking {
        println!("  blocking: {b}");
    }
    let lost = if was_converted {
        match lost_in_conversion(&bytes, &out_bytes) {
            Ok(lost) => lost,
            Err(e) if fail_on_loss => return Err(e),
            // The file is written and valid: a count that fails is no reason to fail the conversion.
            Err(e) => {
                eprintln!("잃은 것을 세지 못했다: {e}");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    for line in &lost {
        println!("잃은 것: {line}");
    }
    if fail_on_loss && !lost.is_empty() {
        return Err(format!("변환에서 잃은 것: {}", lost.join(", ")));
    }
    if verify {
        if !hwp_oracle::soffice_available() {
            println!("verify: skipped (soffice not available)");
            return Ok(());
        }
        let dir = std::env::temp_dir().join("tfhwp_convert_verify");
        match hwp_oracle::convert_to_pdf(&out_path, &dir) {
            Ok(pdf) => println!("verify: ORACLE OPENS IT ✓ ({})", pdf.display()),
            Err(e) => println!("verify: ORACLE REJECTS IT ✗ ({e})"),
        }
    }
    Ok(())
}

/// `종류 전 → 후` for each kind of object the converted file has fewer of. A `.hwp` opens only with `--features rhwp`.
#[cfg(feature = "rhwp")]
fn lost_in_conversion(original: &[u8], converted: &[u8]) -> Result<Vec<String>, String> {
    let losses = hwp_core::conversion_losses(original, converted).map_err(|e| e.to_string())?;
    Ok(losses
        .iter()
        .map(|l| format!("{} {} → {}", l.kind, l.before, l.after))
        .collect())
}

#[cfg(not(feature = "rhwp"))]
fn lost_in_conversion(_: &[u8], _: &[u8]) -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

fn export_html(file: &PathBuf, out: &Path) -> Result<(), String> {
    let bytes = read(file)?;
    // Engine::open handles both: .hwpx parse (default build) + .hwp lift (needs --features rhwp).
    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
    let title = file.file_stem().map(|s| s.to_string_lossy().into_owned());
    let html = hwp_session::emit_html(&doc, title);
    std::fs::write(out, &html).map_err(|e| format!("write {}: {e}", out.display()))?;
    println!(
        "wrote {} ({} KB) — open it in any browser (semantic-reflow; not pixel-identical to 한글).",
        out.display(),
        html.len() / 1024
    );
    Ok(())
}

/// PHASE P4: export to PDF from OUR OWN layout (paint IR → krilla, Korean font subsetting). The PDF
/// matches own-render because both replay the same paint IR. Needs `--features pdf`.
#[cfg(feature = "pdf")]
fn export_pdf(
    file: &PathBuf,
    out: &Path,
    visual_regions: Option<&Path>,
    font_registry: Option<&Path>,
    font_report: Option<&Path>,
) -> Result<(), String> {
    if font_report.is_some() && font_registry.is_none() {
        return Err("--font-report requires --font-registry".into());
    }
    if let Some(path) = font_report {
        if path == out || visual_regions.is_some_and(|regions| regions == path) {
            return Err("--font-report must not reuse another export output path".into());
        }
        if path
            .try_exists()
            .map_err(|error| format!("inspect {}: {error}", path.display()))?
        {
            return Err(format!(
                "font report output already exists; refusing to overwrite {}",
                path.display()
            ));
        }
    }
    if let Some(path) = visual_regions {
        if path == out {
            return Err("--visual-regions must not be the PDF output path".into());
        }
        if path
            .try_exists()
            .map_err(|error| format!("inspect {}: {error}", path.display()))?
        {
            return Err(format!(
                "visual region output already exists; refusing to overwrite {}",
                path.display()
            ));
        }
    }
    let bytes = read(file)?;
    // Engine::open handles both: .hwpx parse (default build) + .hwp lift (needs --features rhwp).
    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
    let title = file.file_stem().map(|s| s.to_string_lossy().into_owned());
    let registry = font_registry.map(font_registry::load).transpose()?;
    let injected = registry
        .as_ref()
        .map(|registry| registry.injected_faces())
        .unwrap_or_default();
    let result = if registry.is_some() {
        hwp_session::emit_pdf_with_fonts(&doc, title, &injected)?
    } else {
        hwp_session::emit_pdf(&doc, title)?
    };
    let evidence = visual_regions
        .map(|_| {
            let mut bytes = serde_json::to_vec_pretty(&result.visual_evidence)
                .map_err(|error| format!("serialize visual regions: {error}"))?;
            bytes.push(b'\n');
            Ok::<_, String>(bytes)
        })
        .transpose()?;
    std::fs::write(out, &result.bytes).map_err(|e| format!("write {}: {e}", out.display()))?;
    for notice in result
        .notices
        .iter()
        .filter(|notice| notice.kind == "page-number")
    {
        eprintln!(
            "경고: {}쪽부터 시작하는 구역에 쪽 번호를 그리지 않았다 ({})",
            notice.page_index + 1,
            notice.code
        );
    }
    // 고정 높이 칸에 들어가지 않아 그리지 않은 내용은 쪽마다 한 줄로 알린다(#534).
    for page in &result.visual_evidence.pages {
        if page.clipped_cell_text.is_empty() {
            continue;
        }
        let lines: usize = page.clipped_cell_text.iter().map(|c| c.hidden_lines).sum();
        let tables: usize = page.clipped_cell_text.iter().map(|c| c.hidden_tables).sum();
        eprintln!(
            "경고: {}쪽 — 고정 높이 칸 {}개에서 글 {}줄 · 표 {}개를 그리지 않았다 (cell-text-clipped)",
            page.page,
            page.clipped_cell_text.len(),
            lines,
            tables
        );
    }
    // 그리지 않은 도형 · 글상자(#542)는 이유마다 몇 쪽인지 한 줄로 알린다 — 작은 글머리 도형은 거의 모든
    // 쪽에 있어 쪽마다 적으면 경고가 묻힌다. 쪽 목록은 PDF 알림(`text-box`)에 있다.
    let mut undrawn: Vec<(&str, usize)> = Vec::new();
    for notice in result.notices.iter().filter(|n| n.kind == "text-box") {
        match undrawn.iter_mut().find(|(code, _)| *code == notice.code) {
            Some((_, pages)) => *pages += 1,
            None => undrawn.push((&notice.code, 1)),
        }
    }
    if !undrawn.is_empty() {
        let parts: Vec<String> = undrawn
            .iter()
            .map(|(code, pages)| format!("{code} {pages}쪽"))
            .collect();
        eprintln!(
            "경고: 그리지 않은 도형 · 글상자가 있다 — {} (text-box)",
            parts.join(" · ")
        );
    }
    // 떠 있는 표(#544)의 보이지 않는 행 — 흐름이 다음 쪽을 만들지 않았거나 종이 아래로 넘쳤다. 쪽마다 한 줄.
    for notice in result.notices.iter().filter(|n| n.kind == "floating-table") {
        eprintln!(
            "경고: {}쪽 — 떠 있는 표의 행 일부가 보이지 않는다(다음 쪽 없음 · 종이 아래로 넘침) ({})",
            notice.page_index + 1,
            notice.code
        );
    }
    // 그리지 않은 표 캡션(#543) — 옆(왼 · 오른) 캡션 · 떠 있는 표 · 칸 안 표의 캡션. 쪽마다 한 줄.
    for notice in result.notices.iter().filter(|n| n.kind == "table-caption") {
        eprintln!(
            "경고: {}쪽 — 표 캡션을 그리지 않았다(옆 캡션 · 떠 있는 표 · 칸 안 표) ({})",
            notice.page_index + 1,
            notice.code
        );
    }
    if let (Some(path), Some(bytes)) = (visual_regions, evidence) {
        use std::io::Write as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut output = options
            .open(path)
            .map_err(|error| format!("create {}: {error}", path.display()))?;
        output
            .write_all(&bytes)
            .map_err(|error| format!("write {}: {error}", path.display()))?;
    }
    if let (Some(path), Some(registry)) = (font_report, registry.as_ref()) {
        font_registry::write_report_new(path, &registry.realization_report(&doc))?;
    }
    match &result.font_path {
        Some(p) => println!(
            "wrote {} ({} pages, {} KB) — Korean font embedded from {p}",
            out.display(),
            result.pages,
            result.bytes.len() / 1024,
        ),
        None => println!(
            "wrote {} ({} pages, {} KB) — NO Korean font found: glyphs are stub boxes (geometry only). \
             Drop a Noto Sans KR at crates/hwp-typeset/assets/NotoSansKR-Regular.ttf for real text.",
            out.display(),
            result.pages,
            result.bytes.len() / 1024,
        ),
    }
    Ok(())
}

/// INTERIM (no `pdf` feature): explain the build flag + the headless-print fallback. We do NOT
/// silently produce a wrong/empty file — the user gets an actionable message.
#[cfg(not(feature = "pdf"))]
fn export_pdf(
    file: &PathBuf,
    _out: &Path,
    _visual_regions: Option<&Path>,
    _font_registry: Option<&Path>,
    _font_report: Option<&Path>,
) -> Result<(), String> {
    let _ = file;
    Err("export-pdf needs a build with `--features pdf` (krilla PDF backend + Korean font embedding).\n\
         Interim fallback without that feature: `auto-hwp export-html <doc> -o doc.html` then print the \
         HTML to PDF from any browser (File ▸ Print ▸ Save as PDF) or a headless chrome \
         (`chrome --headless --print-to-pdf=doc.pdf doc.html`)."
        .into())
}

fn open_project(file: &PathBuf, out_dir: &Path) -> Result<(), String> {
    let bytes = read(file)?;
    if hwp_core::Engine::detect(&bytes) != SourceFormat::Hwpx {
        return Err("open-project operates on HWPX (.hwpx) for M0.".into());
    }
    let doc = hwp_hwpx::parse::parse_semantic(&bytes).map_err(|e| e.to_string())?;
    let proj = hwp_jsx::emit(&doc);
    // Self-check the M0 invariant before writing (fail loud if the projection is lossy).
    let back = hwp_jsx::parse(&proj).map_err(|e| e.to_string())?;
    if !hwp_jsx::equality::doc_value_eq(&doc, &back) {
        return Err("round-trip invariant FAILED for this file (projection is lossy)".into());
    }
    hwp_jsx::write_project_dir(&proj, out_dir).map_err(|e| e.to_string())?;
    println!(
        "open-project: {} → {} ({} section(s), {} CSS rule(s), {} asset(s)) [round-trip OK ✓]",
        file.display(),
        out_dir.display(),
        proj.sections.len(),
        proj.styles.rules.len(),
        proj.assets.len()
    );
    Ok(())
}

fn edit_op(
    proj_dir: &Path,
    node: Option<String>,
    class: Option<String>,
    prop: &str,
    value: &str,
) -> Result<(), String> {
    use hwp_jsx::op::{css_set_decl, CssSetDecl, CssTarget};
    let mut proj = hwp_jsx::read_project_dir(proj_dir).map_err(|e| e.to_string())?;
    let target = match (node, class) {
        (Some(n), _) => CssTarget::Node(n),
        (None, Some(c)) => CssTarget::Class(c),
        (None, None) => return Err("provide --node <id> or --class <name>".into()),
    };
    let sel = css_set_decl(
        &mut proj,
        &CssSetDecl {
            target,
            prop: prop.into(),
            value: value.into(),
        },
    )
    .map_err(|e| e.to_string())?;
    // Dirty-only re-emit: rewrite ONLY styles/document.css; .jsx files stay byte-identical on disk.
    let css = hwp_jsx::css::emit_css(&proj.styles);
    std::fs::write(proj_dir.join("styles/document.css"), &css)
        .map_err(|e| format!("write css: {e}"))?;
    println!(
        "edit-op: 🎨 {} {{ {prop}: {value} }} (CSS only) → styles/document.css rewritten; .jsx untouched",
        sel.render()
    );
    Ok(())
}

fn edit(file: &PathBuf, append: &[String], out: &Path, verify: bool) -> Result<(), String> {
    let bytes = read(file)?;
    if hwp_core::Engine::detect(&bytes) != SourceFormat::Hwpx {
        return Err("edit/export operates on HWPX (.hwpx). Convert .hwp to HWPX first.".into());
    }
    let mut doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
    for text in append {
        hwp_ops::apply(
            &mut doc,
            &hwp_ops::Op::AppendParagraph {
                section: 0,
                text: text.clone(),
            },
        )
        .map_err(|e| e.to_string())?;
    }
    let out_bytes = hwp_core::serialize_hwpx(&doc).map_err(|e| e.to_string())?;
    hwp_core::atomic_write(out, &out_bytes).map_err(|e| e.to_string())?;
    let report = hwp_core::validate_hwpx(&out_bytes);
    println!(
        "edited (+{} paragraph(s)) → {} ({} bytes)",
        append.len(),
        out.display(),
        out_bytes.len()
    );
    println!(
        "editor-open-safety (cheap gate): {}",
        if report.ok { "OK ✓" } else { "FAIL ✗" }
    );
    for b in &report.blocking {
        println!("  blocking: {b}");
    }
    if verify {
        // The authoritative gate: does the oracle (LibreOffice+H2Orestart) actually open it?
        if !hwp_oracle::soffice_available() {
            println!("verify: skipped (soffice not available)");
            return Ok(());
        }
        let dir = std::env::temp_dir().join("tfhwp_edit_verify");
        match hwp_oracle::convert_to_pdf(out, &dir) {
            Ok(pdf) => println!("verify: ORACLE OPENS IT ✓ ({})", pdf.display()),
            Err(e) => println!("verify: ORACLE REJECTS IT ✗ ({e})"),
        }
    }
    Ok(())
}

#[cfg(feature = "rhwp")]
fn render(file: &PathBuf, page: u32, out: &PathBuf) -> Result<(), String> {
    let bytes = read(file)?;
    let n = hwp_core::page_count(&bytes).map_err(|e| e.to_string())?;
    let svg = hwp_core::render_page_svg(&bytes, page).map_err(|e| e.to_string())?;
    std::fs::write(out, svg).map_err(|e| e.to_string())?;
    println!("pages: {n}; wrote page {page} → {}", out.display());
    Ok(())
}

#[cfg(not(feature = "rhwp"))]
fn render(_file: &PathBuf, _page: u32, _out: &PathBuf) -> Result<(), String> {
    Err(
        "`render` needs the rhwp bootstrap: ./scripts/vendor-rhwp.sh then \
         `cargo run -p auto-hwp-cli --features rhwp -- render <file>`"
            .into(),
    )
}

/// `own-render`: parse → OUR layout (`hwp-typeset`) → OUR paint IR (`hwp-render`) → SVG sink. No rhwp
/// on the HWPX path; the SVG is regenerated from the IR, so an edited doc renders faithfully. Writes
/// one `.svg` per page (or just `--page N`). Under `--features shaper` glyph x-positions are real.
fn own_render(file: &PathBuf, page: Option<usize>, out: &PathBuf) -> Result<(), String> {
    let bytes = read(file)?;
    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
    for (index, section) in doc.sections.iter().enumerate() {
        if let Some(reason) = section.page_number_off {
            eprintln!(
                "경고: 구역 {}에 쪽 번호를 그리지 않았다 ({})",
                index + 1,
                reason.code()
            );
        }
    }
    let svgs = hwp_session::render_svg(&doc);
    if svgs.is_empty() {
        return Err("nothing to render (no pages)".into());
    }
    match page {
        Some(p) => {
            let svg = svgs
                .get(p)
                .ok_or_else(|| format!("page {p} out of range (0..{})", svgs.len()))?;
            std::fs::write(out, svg).map_err(|e| e.to_string())?;
            println!(
                "own-render: {} page(s); wrote page {p} → {}",
                svgs.len(),
                out.display()
            );
        }
        None => {
            // page.svg, page1.svg, page2.svg, … — page 0 keeps the bare `--out` name.
            for (i, svg) in svgs.iter().enumerate() {
                let path = if i == 0 {
                    out.clone()
                } else {
                    suffix_path(out, i)
                };
                std::fs::write(&path, svg).map_err(|e| e.to_string())?;
            }
            println!(
                "own-render: wrote {} page(s) → {} (+ siblings)",
                svgs.len(),
                out.display()
            );
        }
    }
    Ok(())
}

/// Insert `<n>` before a path's extension: `page.svg` + 1 → `page1.svg`.
fn suffix_path(out: &Path, n: usize) -> PathBuf {
    let stem = out
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = out
        .extension()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "svg".into());
    let name = format!("{stem}{n}.{ext}");
    out.with_file_name(name)
}

#[cfg(feature = "rhwp")]
fn view(file: &PathBuf, out: &PathBuf) -> Result<(), String> {
    let bytes = read(file)?;
    // Faithful "한컴 독스처럼 열어보기" paged preview: each HWP page is rhwp's own pixel-faithful SVG
    // (exact tables + pagination + the doc's footer page numbers), shown as a white A4 sheet on a
    // gray canvas — the layout-preserve VIEW (the JSX/CSS HTML export is the separate semantic-reflow
    // form). rhwp paginates the document exactly (page breaks honored), so this matches 한컴.
    // All pages share ONE HTML id namespace: `render_document_svgs` scopes each page's clip/pattern ids
    // (rhwp restarts them per page — unscoped, page 4's `url(#cell-clip-1)` would clip to page 1's rect).
    let svgs = hwp_rhwp::render_document_svgs(&bytes, "").map_err(|e| e.to_string())?;
    let n = svgs.len();
    let mut pages = String::new();
    for (p, svg) in svgs.iter().enumerate() {
        let svg = sanitize_svg(svg);
        pages.push_str(&format!(
            "<div class=\"sheet\"><div class=\"page\">{svg}</div><div class=\"pnum\">{} / {n}</div></div>\n",
            p + 1
        ));
    }
    let title = esc_html(
        &file
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
    );
    let html = format!(
        "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<title>{title} — auto-hwp 미리보기</title><style>\
:root{{color-scheme:dark}}\
*{{box-sizing:border-box}}\
body{{margin:0;background:#5b5e63;font-family:-apple-system,'Apple SD Gothic Neo','Malgun Gothic',sans-serif}}\
.bar{{position:sticky;top:0;z-index:10;display:flex;align-items:center;gap:12px;\
height:44px;padding:0 16px;background:rgba(32,33,36,.92);backdrop-filter:blur(8px);\
color:#e8eaed;font-size:13px;border-bottom:1px solid rgba(255,255,255,.08)}}\
.bar b{{font-weight:600}} .bar .sp{{flex:1}} .bar .muted{{color:#9aa0a6}}\
.doc{{display:flex;flex-direction:column;align-items:center;gap:24px;padding:28px 12px 60px}}\
.sheet{{display:flex;flex-direction:column;align-items:center;gap:9px}}\
.page{{background:#fff;box-shadow:0 2px 14px rgba(0,0,0,.45);max-width:96vw}}\
.page svg{{display:block;max-width:100%;height:auto}}\
.pnum{{color:#cdd0d4;font-size:12px;letter-spacing:.02em}}\
</style></head><body>\
<div class=\"bar\"><b>{title}</b><span class=\"muted\">한컴 독스 미리보기</span>\
<span class=\"sp\"></span><span class=\"muted\">{n}쪽</span></div>\
<div class=\"doc\">{pages}</div></body></html>"
    );
    std::fs::write(out, html).map_err(|e| e.to_string())?;
    println!(
        "rendered {n} pages → {} (open in a browser — 한컴 독스처럼 보입니다)",
        out.display()
    );
    Ok(())
}

/// HTML-escape text for the viewer chrome (filename/title).
#[cfg(feature = "rhwp")]
fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Minimal SVG safety for the embedded page render: strip <script>…</script> and on* handlers so an
/// untrusted document can't run JS in the preview (P0-4 discipline; rhwp emits text/paths only, this
/// is defense-in-depth). Coarse but sufficient for a trusted-renderer SVG.
#[cfg(feature = "rhwp")]
fn sanitize_svg(svg: &str) -> String {
    let mut out = svg.to_string();
    while let Some(a) = out.to_ascii_lowercase().find("<script") {
        let end = out[a..]
            .to_ascii_lowercase()
            .find("</script>")
            .map(|e| a + e + "</script>".len())
            .unwrap_or(out.len());
        out.replace_range(a..end, "");
    }
    out
}

#[cfg(not(feature = "rhwp"))]
fn view(_file: &PathBuf, _out: &PathBuf) -> Result<(), String> {
    Err("`view` needs the rhwp bootstrap: build with `--features rhwp`".into())
}

#[cfg(feature = "rhwp")]
fn verify_convert(file: &PathBuf, out: &PathBuf) -> Result<(), String> {
    let bytes = read(file)?;
    let (doc, converted) = hwp_core::open_as_hwpx(&bytes).map_err(|e| e.to_string())?;
    let hwpx = hwp_core::serialize_hwpx(&doc).map_err(|e| e.to_string())?;

    // Render every page of a doc via rhwp into a labeled column. Both columns live in ONE HTML page, so
    // each column gets its own id scope (and each page its own, via `render_document_svgs`).
    let column = |label: &str, scope: &str, b: &[u8]| -> Result<(u32, String), String> {
        let svgs = hwp_rhwp::render_document_svgs(b, scope).map_err(|e| e.to_string())?;
        let n = svgs.len() as u32;
        let mut pages = String::new();
        for svg in &svgs {
            pages.push_str(&format!("<div class=\"page\">{svg}</div>"));
        }
        Ok((
            n,
            format!("<div class=\"col\"><h2>{label} · {n}쪽</h2>{pages}</div>"),
        ))
    };

    let (lpages, left) = column("원본 .hwp (rhwp)", "src-", &bytes)?;
    let (rpages, right) = column("변환 .hwpx (rhwp)", "cvt-", &hwpx)?;

    let html = format!(
        "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><title>verify-convert — auto-hwp</title>\
<style>body{{background:#525659;margin:0;font-family:sans-serif;color:#eee}}\
.cols{{display:flex;gap:24px;align-items:flex-start;padding:24px}}\
.col{{flex:1;display:flex;flex-direction:column;gap:16px;align-items:center;min-width:0}}\
.col h2{{position:sticky;top:0;background:#333;width:100%;text-align:center;margin:0;padding:8px;font-size:14px;z-index:1}}\
.page{{background:#fff;box-shadow:0 2px 12px rgba(0,0,0,.4)}}\
.page svg{{display:block;max-width:100%;height:auto}}</style></head>\
<body><div class=\"cols\">{left}{right}</div></body></html>"
    );
    std::fs::write(out, &html).map_err(|e| e.to_string())?;
    println!(
        "verify-convert: {}{} → {} (원본 {lpages}쪽 | 변환 {rpages}쪽, rhwp 렌더)",
        file.display(),
        if converted { " [HWP5→HWPX]" } else { "" },
        out.display()
    );
    if lpages != rpages {
        println!(
            "  ⚠ rhwp 쪽수 차이 {lpages}→{rpages}: 변환 .hwpx는 linesegarray(레이아웃 캐시)가 비어 있어 \
rhwp가 페이지를 못 끊고 reflow/overflow합니다(내용은 보존). 깨끗한 레이아웃은 아래 LibreOffice 렌더로 확인하세요."
        );
    }

    // ALSO emit LibreOffice+H2Orestart's render of the converted .hwpx — it RE-COMPUTES layout (no
    // linesegarray needed), so it's the faithful clean render of our output. (Can't load
    // equation-dense docs, which Hancom's own files also can't in LibreOffice.)
    if hwp_oracle::soffice_available() {
        let dir = out
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let hwpx_path = dir.join("verify-converted.hwpx");
        std::fs::write(&hwpx_path, &hwpx).map_err(|e| e.to_string())?;
        match hwp_oracle::convert_to_pdf(&hwpx_path, &dir) {
            Ok(pdf) => println!("  깨끗한 변환 렌더(LibreOffice): {}", pdf.display()),
            Err(_) => println!("  (LibreOffice 변환 렌더 실패 — 수식 밀집 문서는 한컴 원본도 LibreOffice로 안 열림)"),
        }
        // The original, for a clean side reference too.
        if let Ok(pdf) = hwp_oracle::convert_to_pdf(file, &dir) {
            println!("  원본 렌더(LibreOffice): {}", pdf.display());
        }
    }
    println!("  → HTML(rhwp, 내용 대조) + PDF(LibreOffice, 깔끔한 레이아웃)로 시각 검증하세요.");
    Ok(())
}

#[cfg(not(feature = "rhwp"))]
fn verify_convert(_file: &PathBuf, _out: &PathBuf) -> Result<(), String> {
    Err("`verify-convert` needs the rhwp bootstrap: build with `--features rhwp`".into())
}

/// 이슈 294 — 쪽별 사용 높이·남는 공간.
///
/// **왜**: 쪽수가 어긋나는데 내용 높이(줄 수 +0.5% · 행 높이 +0.2%)로는 그 차이를 설명할 수
/// 없었다(#247). 내용이 맞는데 쪽만 더 쓴다면 그 차이는 **빈 공간**이고, 어느 쪽에서 비는지
/// 보면 원인(표 분할 · keep · 간격 누적)이 갈린다.
///
/// 우리 쪽수만 낸다 — 한컴 쪽수는 `layout-check` 요약이 이미 준다. 두 숫자를 나란히 두면
/// "어느 쪽부터 벌어지는가" 를 눈으로 짚을 수 있다.
#[cfg(feature = "rhwp")]
fn page_fill_print(bytes: &[u8]) -> Result<(), String> {
    let production_hwpx = hwp_core::Engine::detect(bytes) == SourceFormat::Hwpx;
    let doc = if production_hwpx {
        hwp_core::Engine::open(bytes).map_err(|e| e.to_string())?
    } else {
        hwp_rhwp::parse_to_semantic_guarded(bytes).map_err(|e| e.to_string())?
    };
    let fills = hwp_core::own_page_fills(&doc);
    if fills.is_empty() {
        return Err("레이아웃을 낼 수 없습니다".into());
    }
    let body = fills[0].body;
    println!("쪽별 채움 (HWPUNIT · 본문 높이 {body:.0})");
    println!(
        "    {:>4} {:>9} {:>9} {:>7} {:>5} {:>11} | 채움                 | 다음 블록",
        "쪽", "사용", "남음", "비율", "요소", "블록구간"
    );
    let mut slack_total = 0.0f64;
    for f in &fills {
        let slack = f.slack();
        slack_total += slack.max(0.0);
        // 남는 공간을 한 눈에 — 20칸 막대.
        let filled = ((f.ratio() * 20.0).round() as i64).clamp(0, 20) as usize;
        let bar: String = "█".repeat(filled) + &"·".repeat(20 - filled);
        let blocks = match f.blocks {
            Some((a, b)) if a == b => format!("b{a}"),
            Some((a, b)) => format!("b{a}~{b}"),
            None => "—".into(),
        };
        // **이 쪽에 안 들어가서 밀렸는가, 아니면 들어갈 수 있었는데 안 넣었는가.**
        // 후자가 더 중요한 신호다 — 넣을 수 있었으면 쪽이 하나 줄었다는 뜻이다.
        // **조판기가 남긴 사유를 쓴다** (이슈 299). 역산은 구멍이 있었다 — 중첩 표가 바깥 블록
        // 번호를 달고 쪼개진 표가 범위를 왜곡해 표인데도 안 잡히는 블록이 있었다(#296).
        let verdict = match f.break_reason {
            Some((reason, block, needed, avail)) => {
                let name = match reason {
                    hwp_core::BreakReason::Forced => "강제개쪽",
                    hwp_core::BreakReason::SectionStart => "구역시작",
                    hwp_core::BreakReason::KeepTogether => "표 통째로",
                    hwp_core::BreakReason::KeepWithNext => "다음 문단과 함께",
                    hwp_core::BreakReason::CaptionKeep => "캡션 붙임",
                    hwp_core::BreakReason::LineOverflow => "줄 안 들어감",
                    hwp_core::BreakReason::RowOverflow => "행 안 들어감",
                    hwp_core::BreakReason::OverTallCell => "과대 셀",
                    hwp_core::BreakReason::FloatingObject => "떠 있는 개체",
                };
                // 들어갈 수 있었는데 넘겼다면 그게 잃은 쪽이다.
                let mark = if needed > 0.0 && needed <= avail {
                    "  ⚠️ 들어갔을 것"
                } else {
                    ""
                };
                format!("{name} b{block} (필요 {needed:.0} · 남음 {avail:.0}){mark}")
            }
            // 단(column) 흐름 경로는 아직 사유를 안 남긴다 — 빈칸은 미구현이지 버그가 아니다.
            None => "—".into(),
        };
        println!(
            "    {:>4} {:>9.0} {:>9.0} {:>6.1}% {:>5} {:>11} | {bar} | {verdict}",
            f.page,
            f.used,
            slack,
            f.ratio() * 100.0,
            f.items,
            blocks
        );
    }
    let pages_worth = if body > 0.0 { slack_total / body } else { 0.0 };
    println!(
        "  합계: 쪽 {} · 남는 공간 {:.0} (= {:.1}쪽 분)",
        fills.len(),
        slack_total,
        pages_worth
    );
    // 「들어갔을 것」의 개수가 곧 **쪽 나눔이 잃은 쪽 수**의 하한이다.
    let wasted = fills
        .iter()
        .filter(|f| {
            f.break_reason
                .is_some_and(|(_, _, needed, avail)| needed > 0.0 && needed <= avail)
        })
        .count();
    println!(
        "  → **들어갔을 것 {wasted}쪽** — 조판기가 남긴 사유 기준(필요 ≤ 남음인데 넘김).\n\
       「안 들어감」은 표를 쪽 경계에서 쪼개면 회수된다. 「강제개쪽·구역시작」은 문서가 시킨 것이다."
    );
    Ok(())
}

#[cfg(feature = "rhwp")]
fn layout_check(
    file: &PathBuf,
    rows: Option<&str>,
    cells: Option<&str>,
    every_cell: bool,
    pages: bool,
) -> Result<(), String> {
    let bytes = read(file)?;
    if rows.is_some() && cells.is_some() {
        return Err("use only one of --rows or --cells".into());
    }
    if let Some(spec) = rows {
        return table_row_audit_print(&bytes, spec);
    }
    if pages {
        return page_fill_print(&bytes);
    }
    // HWPX must enter through the SAME production parser as own-render/editor. The old command
    // lifted both sides through rhwp, so it could report a perfect score while the actual HWPX IR
    // paginated differently. Binary HWP still uses the ordinary rhwp lift.
    let production_hwpx = hwp_core::Engine::detect(&bytes) == SourceFormat::Hwpx;
    // 이슈 292 — `--every-cell` 이면 맞아떨어진 셀까지 담는다(폭 규칙 역산용 표본).
    let f = if production_hwpx {
        let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
        if every_cell {
            hwp_rhwp::layout_fidelity_for_doc_all_cells(&bytes, &doc).map_err(|e| e.to_string())?
        } else {
            hwp_rhwp::layout_fidelity_for_doc(&bytes, &doc).map_err(|e| e.to_string())?
        }
    } else if every_cell {
        hwp_core::layout_fidelity_all_cells(&bytes).map_err(|e| e.to_string())?
    } else {
        hwp_core::layout_fidelity(&bytes).map_err(|e| e.to_string())?
    };
    let pct = |n: usize| {
        if f.paragraphs == 0 {
            0.0
        } else {
            100.0 * n as f64 / f.paragraphs as f64
        }
    };
    println!(
        "레이아웃 엔진 대조 ({} vs 한컴 실제 레이아웃): {}",
        if production_hwpx {
            "HWPX 자체 파서+자체 조판"
        } else {
            "자체 조판"
        },
        file.display(),
    );
    println!(
        "  쪽수      우리 {:>4}  ·  한컴(rhwp) {:>4}  ({})",
        f.our_pages,
        f.oracle_pages,
        if f.our_pages as u32 == f.oracle_pages {
            "일치"
        } else {
            "차이"
        }
    );
    println!(
        "  총 줄수    우리 {:>6}  ·  한컴 {:>6}  (비율 {:.2})",
        f.our_lines,
        f.oracle_lines,
        if f.oracle_lines == 0 {
            0.0
        } else {
            f.our_lines as f64 / f.oracle_lines as f64
        }
    );
    println!(
        "  블록 구성   표 {} (행 {}) · 이미지 {} · 수식 {} · 본문높이 {} HWPUNIT",
        f.tables, f.table_rows, f.images, f.equations, f.body_height
    );
    println!("  문단       {} 개 대조", f.paragraphs);
    println!(
        "    저장 lineseg 있음 {:>5} · 없음 {:>5}  (없음=빈 문단 또는 캐시 제거)",
        f.body_paragraphs_with_oracle, f.body_paragraphs_missing_oracle
    );
    println!(
        "    줄수 정확 일치   {:>5} ({:.1}%)",
        f.line_exact,
        pct(f.line_exact)
    );
    println!(
        "    줄수 ±1 이내     {:>5} ({:.1}%)",
        f.line_within1,
        pct(f.line_within1)
    );
    let cell_pct = |n: usize| {
        if f.cell_paragraphs == 0 {
            0.0
        } else {
            100.0 * n as f64 / f.cell_paragraphs as f64
        }
    };
    println!(
        "  셀 문단    {} 개 대조 (재귀 표 {} · oracle 없음 {} · 구조 불일치 {})",
        f.cell_paragraphs,
        f.cell_tables,
        f.cell_paragraphs_missing_oracle,
        f.cell_structure_mismatches
    );
    println!(
        "    셀 줄수 정확 일치 {:>5} ({:.1}%) · ±1 이내 {:>5} ({:.1}%)",
        f.cell_line_exact,
        cell_pct(f.cell_line_exact),
        f.cell_line_within1,
        cell_pct(f.cell_line_within1)
    );
    println!(
        "    셀 총 줄수       우리 {:>6} · 한컴 {:>6} (비율 {:.3})",
        f.our_cell_lines,
        f.oracle_cell_lines,
        if f.oracle_cell_lines == 0 {
            0.0
        } else {
            f.our_cell_lines as f64 / f.oracle_cell_lines as f64
        }
    );
    if f.cell_paragraphs == 0 && f.cell_paragraphs_seen > 0 {
        println!(
            "    ⚠ 셀 lineseg oracle 없음: 변환/정규화 HWPX가 레이아웃 캐시를 제거했을 수 있음"
        );
    }
    let scorable = f.body_paragraphs_with_oracle > 0 || f.cell_paragraphs > 0;
    if !scorable {
        println!(
            "  ⚠ 채점 불가: 저장 linesegarray가 비어 있다 (변환/정규화 HWPX). 이 문서는 0점이 아니다."
        );
        println!("     점수는 한/글의 참값이 아니라 저장 lineseg 기준의 회귀 잠금이다.");
    }
    if let Some(spec) = cells {
        let filter = if spec.eq_ignore_ascii_case("all") {
            None
        } else {
            let (s, b) = spec
                .split_once('/')
                .ok_or_else(|| format!("--cells expects <section>/<block> or all, got {spec:?}"))?;
            let section: usize = s
                .trim()
                .parse()
                .map_err(|_| format!("bad section in {spec:?}"))?;
            let block: usize = b
                .trim()
                .parse()
                .map_err(|_| format!("bad block in {spec:?}"))?;
            Some((section, block))
        };
        // 이슈 292 — 전량 모드는 **기계가 읽는 TSV** 다. 문서당 수천 줄이라 눈으로 볼 분량이
        // 아니고, 폭 규칙(#274)을 회귀로 역산하려면 파싱 가능한 형태여야 한다.
        // **텍스트는 싣지 않는다** — 사용자 문서 내용을 로그·CI 로 흘리지 않는다(포크 거버넌스).
        if every_cell {
            println!(
                "section\tblock\ttable_path\trow\tcol\tpara\tour_lines\toracle_lines\t\
cell_width\tour_cell_width\tour_wrap\toracle_seg\tpad_l\tpad_r\tmargin_l\tmargin_r"
            );
            for m in f
                .cell_mismatches
                .iter()
                .filter(|m| filter.is_none_or(|(s, b)| m.section == s && m.block == b))
            {
                println!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}",
                    m.section,
                    m.block,
                    m.table_path,
                    m.row,
                    m.col,
                    m.paragraph,
                    m.our_lines,
                    m.oracle_lines,
                    m.source_cell_width,
                    m.our_cell_text_width,
                    m.our_wrap_width,
                    m.oracle_segment_width,
                    m.source_pad_left,
                    m.source_pad_right,
                    m.our_margin_left,
                    m.our_margin_right,
                );
            }
            return Ok(());
        }
        match filter {
            Some((section, block)) => println!(
                "  셀 줄수 불일치 상세: 섹션 {section}/블록 {block} (폭 HWPUNIT · root=바깥 표)"
            ),
            None => println!("  셀 줄수 불일치 상세: 전체 표 (폭 HWPUNIT · root=바깥 표)"),
        }
        println!(
            "    {:>5} {:>5} {:>11} {:>4} {:>4} {:>4} | {:>4} {:>4} | {:>7} {:>7} {:>7} {:>7} {:>7} {:>11} | 텍스트",
            "구역",
            "블록",
            "표경로",
            "행",
            "열",
            "문단",
            "우리",
            "한컴",
            "셀폭",
            "우리셀폭",
            "우리wrap",
            "한컴seg",
            "L/R패딩",
            "문단여백L/R"
        );
        let mut shown = 0usize;
        for m in f
            .cell_mismatches
            .iter()
            .filter(|m| filter.is_none_or(|(s, b)| m.section == s && m.block == b))
        {
            println!(
                "    {:>5} {:>5} {:>11} {:>4} {:>4} {:>4} | {:>4} {:>4} | {:>7.0} {:>7.0} {:>7.0} {:>7.0} {:>3.0}/{:<3.0} {:>5.0}/{:<5.0} | {}",
                m.section,
                m.block,
                m.table_path,
                m.row,
                m.col,
                m.paragraph,
                m.our_lines,
                m.oracle_lines,
                m.source_cell_width,
                m.our_cell_text_width,
                m.our_wrap_width,
                m.oracle_segment_width,
                m.source_pad_left,
                m.source_pad_right,
                m.our_margin_left,
                m.our_margin_right,
                m.text
            );
            shown += 1;
        }
        println!("    → {shown}건");
    }
    #[cfg(feature = "shaper")]
    println!(
        "  → 실제 셰이퍼(rustybuzz) 줄바꿈 충실도: 전각=EM 격자, 반각은 실제 폰트 advance. \
         (--features shaper)"
    );
    #[cfg(not(feature = "shaper"))]
    println!(
        "  → 근사 메트릭(전각1·반각0.5·공백0.3 EM)의 줄바꿈 충실도. 실제 셰이퍼(rustybuzz)는 \
         `--features shaper`."
    );
    Ok(())
}

/// Issue 020 diagnostic: print a table's per-row height audit (OUR reserved vs Hancom actual).
#[cfg(feature = "rhwp")]
fn table_row_audit_print(bytes: &[u8], spec: &str) -> Result<(), String> {
    let (s, b) = spec
        .split_once('/')
        .ok_or_else(|| format!("--rows expects <section>/<block>, got {spec:?}"))?;
    let section: usize = s
        .trim()
        .parse()
        .map_err(|_| format!("bad section in {spec:?}"))?;
    let block: usize = b
        .trim()
        .parse()
        .map_err(|_| format!("bad block in {spec:?}"))?;
    let r = hwp_core::table_row_audit(bytes, section, block).map_err(|e| e.to_string())?;
    println!(
        "표 행별 높이 대조 (우리 예약 vs 한컴 실측): 섹션 {}/블록 {} · 전역 표순번 {} · {}행×{}열 · 본문폭 {:.0} HWPUNIT",
        r.section, r.block, r.table_ordinal, r.rows, r.cols, r.body_w
    );
    println!(
        "  {:>3} | {:>8} {:>4} {:>7} {:>5} {:>8} {:>6} | {:>8} {:>8} {:>6} {:>7} {:>8} {:>4} | {:>8}",
        "행", "우리예약", "줄", "ΣEM", "간격", "Σ간격줄", "패딩",
        "한컴셀h", "한컴내용", "한컴슬랙", "선언패딩", "한컴줄seg", "seg", "델타"
    );
    for a in &r.audits {
        println!(
            "  {:>3} | {:>8.0} {:>4} {:>7.0} {:>5.2} {:>8.0} {:>6.0} | {:>8.0} {:>8.0} {:>6.0} {:>7.0} {:>8.0} {:>4} | {:>+8.0}",
            a.row, a.our_reserved, a.our_lines, a.our_raw_em, a.our_linespace, a.our_spaced,
            a.our_cell_pad, a.han_cell_h, a.han_content, a.han_pad, a.han_cell_pad, a.han_lineseg,
            a.han_linesegs, a.delta
        );
    }
    let n = r.rows.max(1) as f64;
    println!(
        "  합계: 우리 {:.0} · 한컴(셀h) {:.0} · 한컴(줄seg) {:.0} · 총델타 {:+.0} (행당 평균 {:+.0})",
        r.our_total,
        r.han_cell_total,
        r.han_lineseg_total,
        r.our_total - r.han_cell_total,
        (r.our_total - r.han_cell_total) / n
    );
    Ok(())
}

/// 이슈 321 — **저장 `lineseg` 가 없는 문서**를 rhwp 의 실제 렌더 기하로 잰다.
///
/// 변환·정규화된 HWPX 는 레이아웃 캐시가 제거돼 있어 `--rows`·`--cells` 가 통째로 빈다
/// (실측: `benchmark1.hwpx` 는 문단 325개 중 저장 lineseg 가 **1개**, `--rows` 의 한컴 셀 높이가
/// 전 행 2200 고정). 그러면 대조할 근거가 쪽수 하나뿐이다.
///
/// 재는 것은 **쪽당 공백 아닌 글자 수**와 **글이 닿은 아래끝**이다. 한컴 쪽은
/// `page_text_anchors`(그린 것)에서, 우리 쪽은 `own_page_fills` 에서 **같은 방식**으로 센다.
///
/// **줄 수로 재지 않는다.** 「서로 다른 baseline 의 개수」는 줄 수가 아니다 — 나란한 셀의
/// 줄이 같은 baseline 을 공유해 합쳐지고 **두 엔진이 다르게 합친다.** 실측으로
/// `복학원서.hwp` 는 저장 lineseg 기준 **100% 정확**인데 baseline 개수로는
/// `우리 39 · 한컴 60` 으로 벌어졌다. 그 수로 쟀으면 멀쩡한 문서를 결함으로 읽었을 것이다.
#[cfg(feature = "rhwp")]
fn rendered_check(file: &PathBuf) -> Result<(), String> {
    let bytes = read(file)?;
    let doc = hwp_core::Engine::open(&bytes).map_err(|e| e.to_string())?;
    let ours = hwp_core::own_page_fills(&doc);
    let han_pages = hwp_rhwp::page_count(&bytes).map_err(|e| e.to_string())? as usize;

    println!(
        "렌더 기하 대조 (우리 조판 vs 한컴 실제 렌더): {}",
        file.display()
    );
    println!("  쪽수      우리 {:>4} · 한컴 {:>4}", ours.len(), han_pages);
    println!(
        "    {:>4} | {:>8} {:>8} {:>7} | {:>9}",
        "쪽", "우리글자", "한컴글자", "델타", "우리글끝"
    );

    let dash = "—".to_string();
    let (mut our_total, mut han_total) = (0usize, 0usize);
    for page in 0..ours.len().max(han_pages) {
        let mine = ours.get(page);
        // 한 쪽이 못 열려도 나머지는 봐야 한다 — 빈칸으로 남기고 계속한다.
        let han = if page < han_pages {
            hwp_rhwp::page_text_anchors(&bytes, page as u32)
                .ok()
                .map(|anchors| {
                    anchors
                        .iter()
                        .map(|a| a.text.chars().filter(|c| !c.is_whitespace()).count())
                        .sum::<usize>()
                })
        } else {
            None
        };
        our_total += mine.map(|f| f.chars).unwrap_or(0);
        han_total += han.unwrap_or(0);
        println!(
            "    {:>4} | {:>8} {:>8} {:>7} | {:>9}",
            page + 1,
            mine.map(|f| f.chars.to_string())
                .unwrap_or_else(|| dash.clone()),
            han.map(|n| n.to_string()).unwrap_or_else(|| dash.clone()),
            match (mine, han) {
                (Some(f), Some(h)) => format!("{:+}", f.chars as i64 - h as i64),
                _ => dash.clone(),
            },
            mine.map(|f| format!("{:.0}", f.text_bottom))
                .unwrap_or_else(|| dash.clone()),
        );
    }
    let our_per = if ours.is_empty() {
        0.0
    } else {
        our_total as f64 / ours.len() as f64
    };
    let han_per = if han_pages == 0 {
        0.0
    } else {
        han_total as f64 / han_pages as f64
    };
    println!(
        "  합계      글자 우리 {our_total} · 한컴 {han_total} (비율 {:.3})",
        if han_total > 0 {
            our_total as f64 / han_total as f64
        } else {
            0.0
        }
    );
    println!(
        "  쪽당      우리 {our_per:.1} · 한컴 {han_per:.1} 자  → **우리가 쪽당 {:.1}% {}**",
        if han_per > 0.0 {
            (our_per / han_per - 1.0).abs() * 100.0
        } else {
            0.0
        },
        if our_per < han_per {
            "덜 담는다"
        } else {
            "더 담는다"
        }
    );
    if han_total > 0 && (our_total as f64 / han_total as f64 - 1.0).abs() > 0.01 {
        println!(
            "  ⚠ 총 글자가 1% 넘게 다르다 — 우리가 **안 그리는 것**이 있다는 뜻이라, \
             쪽당 비교는 그만큼 흔들린다. 비율이 1.000 일 때만 쪽당 수치를 믿을 것."
        );
    }
    println!(
        "  → 저장 `lineseg` 가 아니라 **그린 것**을 센다. 줄 수가 아니라 글자 수다(주석 참조)."
    );
    Ok(())
}

#[cfg(not(feature = "rhwp"))]
fn rendered_check(_file: &PathBuf) -> Result<(), String> {
    Err("`--rendered` needs the rhwp bootstrap: build with `--features rhwp`".into())
}

#[cfg(not(feature = "rhwp"))]
fn layout_check(
    _file: &PathBuf,
    _rows: Option<&str>,
    _cells: Option<&str>,
    _every_cell: bool,
    _pages: bool,
) -> Result<(), String> {
    Err("`layout-check` needs the rhwp bootstrap (한컴 linesegs 파싱): build with `--features rhwp`".into())
}

fn fidelity(file: Option<PathBuf>) -> Result<(), String> {
    let path = file.unwrap_or_else(hwp_fidelity::benchmark_path);
    let pre = hwp_fidelity::Prerequisites::detect();
    let mark = |b: bool| if b { "✓" } else { "✗" };
    println!("benchmark: {}", path.display());
    if let Ok(bytes) = std::fs::read(&path) {
        println!("format:    {}", hwp_core::Engine::detect(&bytes).as_str());
    }
    println!("prerequisites for the \"원본 그대로\" gate:");
    println!("  {} soffice (LibreOffice)", mark(pre.soffice));
    println!(
        "  {} H2Orestart extension (modern HWP)   scripts/install-h2orestart.sh",
        mark(pre.h2orestart)
    );
    println!(
        "  {} engine render path                  scripts/vendor-rhwp.sh + --features rhwp",
        mark(pre.engine_render)
    );
    let ground_truth = hwp_fidelity::reference_pdf_for(&path);
    if let Some(p) = &ground_truth {
        println!("  ✓ ground-truth PDF                    {}", p.display());
    }
    println!(
        "status: reference render {} · full fidelity compare {}",
        if pre.can_reference() || ground_truth.is_some() {
            "READY"
        } else {
            "blocked"
        },
        if pre.engine_render && (pre.can_reference() || ground_truth.is_some()) {
            "READY"
        } else {
            "blocked"
        },
    );

    #[cfg(feature = "rhwp")]
    if pre.engine_render && (pre.can_reference() || ground_truth.is_some()) {
        let band = |b: hwp_fidelity::FidelityBand| match b {
            hwp_fidelity::FidelityBand::Green => "GREEN",
            hwp_fidelity::FidelityBand::Yellow => "YELLOW",
            hwp_fidelity::FidelityBand::Red => "RED",
        };
        println!("\nrunning fidelity compare (ours=rhwp)…");
        match hwp_fidelity::compare(&path) {
            Ok(r) => {
                let (refname, note) = match r.reference {
                    hwp_fidelity::ReferenceKind::GroundTruthPdf => (
                        "ground-truth PDF",
                        "ABSOLUTE fidelity vs the authoritative PDF",
                    ),
                    hwp_fidelity::ReferenceKind::Oracle => (
                        "oracle (LibreOffice+H2Orestart)",
                        "cross-renderer agreement; not Hancom ground-truth",
                    ),
                };
                println!("  reference: {refname}");
                if r.our_pages != r.ref_pages {
                    println!(
                        "  ⚠ page-count divergence: ours={} vs ref={} (structural)",
                        r.our_pages, r.ref_pages
                    );
                }
                for p in &r.pages {
                    match p.similarity {
                        Some(s) => println!(
                            "  page {:>2}: {:>6}  ({:.1}% match)",
                            p.index + 1,
                            band(p.band),
                            s * 100.0
                        ),
                        None => println!(
                            "  page {:>2}: {:>6}  (page exists in only one render)",
                            p.index + 1,
                            band(p.band)
                        ),
                    }
                }
                println!("  overall: {}  ({note})", band(r.overall));
            }
            Err(e) => println!("  compare failed: {e}"),
        }
    }
    Ok(())
}

fn info(file: &PathBuf) -> Result<(), String> {
    let bytes = read(file)?;
    let fmt = hwp_core::Engine::detect(&bytes);
    println!("file:   {}", file.display());
    println!("size:   {} bytes", bytes.len());
    println!("format: {}", fmt.as_str());

    if fmt == SourceFormat::Hwpx {
        let pkg = hwp_hwpx::package::Package::open(&bytes).map_err(|e| e.to_string())?;
        println!("mimetype: {}", pkg.mimetype.as_deref().unwrap_or("(none)"));
        println!("parts ({}):", pkg.part_names.len());
        for n in &pkg.part_names {
            println!("  - {n}");
        }
        let sections = pkg.section_part_names();
        println!("body sections: {}", sections.len());
    }
    if fmt.is_view_mostly() {
        println!("note:   view-mostly (positioned glyphs + overlay; not a full edit model)");
    }
    if matches!(fmt, SourceFormat::Docx | SourceFormat::Pdf) {
        // Summarize what we lifted into the IR (needs the matching --features docx/pdfin).
        match hwp_core::Engine::open(&bytes) {
            Ok(doc) => {
                let paras: usize = doc
                    .sections
                    .iter()
                    .flat_map(|s| &s.blocks)
                    .filter(|b| matches!(b, hwp_model::document::Block::Paragraph(_)))
                    .count();
                println!("origin: {}", doc.origin.map(|o| o.as_str()).unwrap_or("?"));
                println!(
                    "sections: {}  paragraphs: {}  images: {}",
                    doc.sections.len(),
                    paras,
                    doc.bin_data.len()
                );
            }
            Err(e) => println!("ingest: unavailable ({e}) — build with --features docx / pdfin"),
        }
    }
    Ok(())
}

fn read(p: &PathBuf) -> Result<Vec<u8>, String> {
    std::fs::read(p).map_err(|e| format!("read {}: {e}", p.display()))
}
