//! Each case of `zod_cases.json` answered as zod answered it (`tools/zod-cases.mts`).

use eodia_contracts::schemas;
use serde_json::{json, Value};

#[test]
fn schemas_answer_as_zod() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("zod_cases.json")).unwrap();
    let all = schemas::all();
    let mut failures = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let name = c["schema"].as_str().unwrap();
        let (_, schema) = all.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("schéma inconnu : {name}"));
        let got = match schema.parse(&c["input"]) {
            Ok(v) => json!({ "ok": v }),
            Err(issues) => json!({ "issues": issues }),
        };
        // Compared as text: key order matters to the clients that show `details`.
        let (got_text, expected_text) = (got.to_string(), c["expected"].to_string());
        if got_text != expected_text {
            failures.push(format!("#{i} {name}\n  zod  : {}\n  rust : {got}", c["expected"]));
        }
    }
    assert!(failures.is_empty(), "{} écart(s) :\n{}", failures.len(), failures.join("\n"));
}