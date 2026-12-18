//! cargo run -q -p hwp-session --features form-schema --example form_schema
use hwp_session::form_ir::HwpFormIR;

fn main() -> serde_json::Result<()> {
    let schema = schemars::schema_for!(HwpFormIR);
    println!("{}", serde_json::to_string_pretty(&schema)?);
    Ok(())
}
