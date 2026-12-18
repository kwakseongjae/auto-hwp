//! Invoked by scripts/generate-intent-schema.mjs.
fn main() {
    let schema = hwp_mcp::schema::intent_schema();
    println!("{}", serde_json::to_string_pretty(&schema).unwrap());
}
