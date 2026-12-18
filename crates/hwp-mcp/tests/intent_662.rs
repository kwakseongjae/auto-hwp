//! Intent v0: direct, atomic batch, Proposal v1 and structural HWPX round trips.
use hwp_mcp::{
    apply_intent_json, apply_intents_json_with, commit_proposal_v1, deserialize_intent,
    export_bytes, open_bytes, outcome_to_json, propose_intents_v1, BatchOptions, Session,
};
use hwp_model::prelude::*;
use serde_json::{json, Value};

fn open(bytes: &[u8]) -> Session {
    let mut session = Session::default();
    open_bytes(&mut session, bytes, "test.hwpx").unwrap();
    session
}

fn apply(s: &mut Session, v: Value) -> Value {
    outcome_to_json(&apply_intent_json(s, &v).unwrap())
}

fn setup() -> Session {
    let mut s = open(include_bytes!(
        "../../../corpus/hwpx/FormattingShowcase.hwpx"
    ));
    apply(
        &mut s,
        json!({"intent":"InsertTableAt","section":0,"index":1,
        "rows":[[{"text":"origin","bold":true},{},{"text":"side"}],[{},{},{}],[{},{},{}]]}),
    );
    s
}

fn table(s: &Session) -> &Table {
    let Block::Table(t) = &s.doc.as_ref().unwrap().doc().sections[0].blocks[1] else {
        panic!("table")
    };
    t
}

fn inspect(s: &mut Session, v: &Value) -> Value {
    apply(s, json!({"intent":"InspectIntent","command":v}))["precondition"].clone()
}

fn edit() -> Value {
    json!({"intent":"SetTableCellRuns","section":0,"index":1,"row":0,"col":0,"runs":[{"text":"new"}]})
}

fn merge() -> Value {
    json!({"intent":"TableMergeCells","section":0,"index":1,"r0":0,"c0":0,"r1":1,"c1":1})
}

fn split() -> Value {
    json!({"intent":"TableSplitCell","section":0,"index":1,"row":0,"col":0})
}

fn revision(s: &Session) -> u64 {
    s.doc.as_ref().unwrap().revision()
}

fn reject(s: &mut Session, command: Value, needle: &str) {
    let before = (revision(s), export_bytes(s).unwrap());
    let msg = apply_intent_json(s, &command)
        .err()
        .expect("expected refusal");
    assert!(msg.contains(needle), "{msg}");
    assert_eq!(before, (revision(s), export_bytes(s).unwrap()));
}

#[test]
fn strict_guards_are_optional_and_never_mutate_on_failure() {
    let mut s = setup();
    let mut command = edit();
    let rev = revision(&s);
    let actual = inspect(&mut s, &command);
    assert_eq!(actual["expect"]["text"], "origin");
    assert_eq!(actual["revision"], rev);
    assert_eq!(revision(&s), rev);
    for (guard, err) in [
        (json!({"revision":rev+1}), "revision mismatch"),
        (json!({"target_id":"other"}), "target_id mismatch"),
        (
            json!({"expect":{"text":"different"}}),
            "expect.text mismatch",
        ),
        (
            json!({"expect":{"digest":"other"}}),
            "expect.digest mismatch",
        ),
        (json!({"expect":{"rows":0}}), "expect.rows mismatch"),
        (json!({"expect":{"typo":1}}), "unknown field"),
        (json!({"targetId":"wrong"}), "unknown field"),
        (json!({"revision":-1}), "invalid precondition"),
    ] {
        command["precondition"] = guard;
        reject(&mut s, command.clone(), err);
    }
    command["precondition"] = actual;
    assert_eq!(
        serde_json::to_value(deserialize_intent(&command).unwrap()).unwrap()["precondition"],
        command["precondition"]
    );
    apply(&mut s, command.clone());
    assert_eq!(revision(&s), rev + 1);
    command["precondition"] = json!({"target_id":command["precondition"]["target_id"]});
    reject(&mut s, command, "target_id mismatch");
    assert_eq!(inspect(&mut s, &edit())["expect"]["text"], "new");
    reject(
        &mut s,
        json!({"intent":"Undo","precondition":{"revision":rev}}),
        "requires an edit",
    );
    apply(&mut s, json!({"intent":"Undo"}));
    assert_eq!(inspect(&mut s, &edit())["expect"]["text"], "origin");
}

#[test]
fn proposal_uses_live_revision_and_successive_values() {
    let mut s = setup();
    let mut first = edit();
    let mut second = edit();
    let rev = revision(&s);
    assert!(rev > 0);
    first["precondition"] = inspect(&mut s, &first);
    second["runs"][0]["text"] = json!("last");
    second["precondition"] = json!({"revision":rev,"expect":{"text":"new"}});
    let p = propose_intents_v1(&mut s, &[first.clone(), second.clone()]).unwrap();
    assert_eq!(first["precondition"], p.intents[0]["precondition"]);
    assert_eq!(revision(&s), rev);
    commit_proposal_v1(&mut s, &p.proposal_id, rev).unwrap();
    assert_eq!(inspect(&mut s, &first)["expect"]["text"], "last");
    assert!(propose_intents_v1(&mut s, &[first])
        .unwrap_err()
        .contains("revision mismatch"));
    apply(&mut s, json!({"intent":"Undo"}));
    assert_eq!(inspect(&mut s, &edit())["expect"]["text"], "origin");
    second["precondition"] = json!({"expect":{"text":"stale"}});
    let err = apply_intents_json_with(
        &mut s,
        &[edit(), second],
        &BatchOptions {
            atomic: true,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(err.0, 1);
    assert!(err.1.contains("expect.text mismatch"));
    assert_eq!(inspect(&mut s, &edit())["expect"]["text"], "origin");
}

fn check_grid(s: &Session, span: usize) {
    let t = table(s);
    assert_eq!((t.rows, t.cols), (3, 3));
    assert_eq!(
        t.cells.iter().filter(|c| c.active).count(),
        10 - span * span
    );
    let c = t
        .cells
        .iter()
        .find(|c| c.active && c.row == 0 && c.col == 0)
        .unwrap();
    assert_eq!((c.row_span, c.col_span), (span, span));
    assert_eq!(hwp_session::cell_plain_text(c), "origin");
    assert!(t
        .cells
        .iter()
        .any(|c| c.col == 2 && hwp_session::cell_plain_text(c) == "side"));
    let layout = hwp_session::verification_layout_inventory(s.doc.as_ref().unwrap().doc()).unwrap();
    assert_eq!(layout.pages, layout.lockstep_pages);
    assert!(layout.tables > 0 && layout.pages > 0);
}

#[test]
fn structural_edits_preserve_content_layout_and_history_across_reopen() {
    let mut s = open(&export_bytes(&setup()).unwrap());
    check_grid(&s, 1);
    let mut m = merge();
    m["precondition"] = json!({"expect":{"rows":3,"cols":4}});
    reject(&mut s, m.clone(), "expect.cols mismatch");
    m["precondition"] = inspect(&mut s, &m);
    let p = propose_intents_v1(&mut s, &[m]).unwrap();
    assert!(p.risks.contains(&"structure-change".to_owned()));
    commit_proposal_v1(&mut s, &p.proposal_id, p.base_revision).unwrap();
    check_grid(&s, 2);
    apply(&mut s, json!({"intent":"Undo"}));
    check_grid(&s, 1);
    apply(&mut s, json!({"intent":"Redo"}));
    check_grid(&s, 2);
    let mut s = open(&export_bytes(&s).unwrap());
    check_grid(&s, 2);
    apply(&mut s, split());
    check_grid(&s, 1);
    check_grid(&open(&export_bytes(&s).unwrap()), 1);
    apply(&mut s, json!({"intent":"Undo"}));
    check_grid(&s, 2);
}

#[test]
fn refuses_crossing_spans_bad_coordinates_and_content_loss() {
    let mut s = setup();
    let mut m = merge();
    m["c1"] = json!(2);
    reject(&mut s, m.clone(), "non-empty cell");
    m["c1"] = json!(3);
    reject(&mut s, m, "invalid rectangle");
    reject(&mut s, split(), "expected a valid merged cell");
    apply(&mut s, merge());
    reject(&mut s, merge(), "existing span");
    let mut covered = split();
    covered["col"] = json!(1);
    reject(&mut s, covered, "active origin");
}

#[test]
fn guarded_edit_requires_an_open_document_before_checking_revision() {
    let mut cmd = edit();
    cmd["precondition"] = json!({"revision": 1});
    assert_eq!(
        apply_intent_json(&mut Session::default(), &cmd)
            .err()
            .unwrap(),
        "no document open"
    );
}

#[test]
fn snapshot_ignores_internal_flags_and_unrelated_content_but_detects_target_edits() {
    let mut s = setup();
    let range = merge();
    let insert = json!({"intent":"InsertParagraphAt","section":0,"index":0,"runs":[]});
    let global = json!({"intent":"Replace","query":"A","replacement":"B","all":true,
        "case_sensitive":false,"whole_word":false});
    let doc = s.doc.as_mut().unwrap().doc_mut();
    doc.bin_data.push(BinData {
        bin_ref: "test".into(),
        kind: "png".into(),
        bytes: vec![0xaa; 1024 * 1024],
    });
    let document = inspect(&mut s, &global);
    let local = inspect(&mut s, &range);
    let position = inspect(&mut s, &insert);
    let cell = inspect(&mut s, &edit());
    let doc = s.doc.as_mut().unwrap().doc_mut();
    let Block::Table(t) = &mut doc.sections[0].blocks[1] else {
        panic!()
    };
    t.dirty.0 = !t.dirty.0;
    t.lines_reflowed = !t.lines_reflowed;
    t.cells[0].dirty.0 = !t.cells[0].dirty.0;
    assert_eq!(inspect(&mut s, &global), document);
    assert_eq!(inspect(&mut s, &edit()), cell);
    let doc = s.doc.as_mut().unwrap().doc_mut();
    doc.bin_data.last_mut().unwrap().bytes[42] ^= 1;
    assert_ne!(
        inspect(&mut s, &global)["expect"]["digest"],
        document["expect"]["digest"]
    );
    let doc = s.doc.as_mut().unwrap().doc_mut();
    let Block::Table(t) = &mut doc.sections[0].blocks[1] else {
        panic!()
    };
    t.cells.iter_mut().find(|c| c.col == 2).unwrap().shade_color = Some(Color::default());
    assert_eq!(inspect(&mut s, &range), local);
    assert_eq!(inspect(&mut s, &insert), position);
    apply(&mut s, edit());
    assert_ne!(inspect(&mut s, &range)["target_id"], local["target_id"]);
    assert_eq!(inspect(&mut s, &insert)["target_id"], position["target_id"]);
    apply(
        &mut s,
        json!({"intent":"SetParagraphText","section":0,"block":0,"text":"changed"}),
    );
    assert_ne!(inspect(&mut s, &insert)["target_id"], position["target_id"]);
}

#[test]
fn range_tracks_merged_origins_and_guarded_batch_uses_local_values() {
    let mut s = setup();
    apply(&mut s, merge());
    let shade = json!({"intent":"SetCellRangeShade","section":0,"index":1,
        "r0":1,"c0":1,"r1":1,"c1":1,"shade":"#ff0000"});
    let before = inspect(&mut s, &shade);
    let mut change = edit();
    change["precondition"] = json!({"expect":{"text":"origin"}});
    let mut append = json!({"intent":"TableAppendRow","section":0,"index":1});
    let tail = inspect(&mut s, &append);
    append["precondition"] = json!({"target_id":tail["target_id"],"expect":{"rows":3,"cols":3}});
    apply_intents_json_with(
        &mut s,
        &[change, append],
        &BatchOptions {
            atomic: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(table(&s).rows, 4);
    let after = inspect(&mut s, &shade);
    assert_ne!(before["target_id"], after["target_id"]);
    let mut change = edit();
    change["runs"][0]["text"] = json!("another");
    apply(&mut s, change);
    assert_ne!(inspect(&mut s, &shade)["target_id"], after["target_id"]);
}
