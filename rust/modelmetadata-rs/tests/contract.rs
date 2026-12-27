use modelmetadata_rs::port::*;
use serde_json::json;

#[test]
fn capability_validation_and_deduplication() {
    assert_eq!(
        clean(json!({"context_window":true,"max_output_tokens":100000000,
        "input_modalities":["text","image","text"],"reasoning":false,"secret":"never"}))
        .unwrap(),
        json!({"max_output_tokens":100000000,"input_modalities":["image","text"],"reasoning":false})
    );
}
#[test]
fn conservative_merge_and_exact_names() {
    let catalog = json!({"a":{"models":{"same":{"limit":{"context":900},"reasoning":true},
        "v/same":{"limit":{"context":100}},"v/other":{"limit":{"context":300}}}},
        "b":{"models":{"same":{"limit":{"context":400},"reasoning":false}}}});
    let out = build(catalog).unwrap();
    assert_eq!(out["same"], json!({"context_window":400,"reasoning":false}));
    assert_eq!(out["v/same"], json!({"context_window":100}));
    assert_eq!(out["other"], out["v/other"]);
}
#[test]
fn unknown_unsupported_and_toggle_are_distinct() {
    assert_eq!(effort_levels(json!(null)).unwrap(), None);
    assert_eq!(effort_levels(json!([])).unwrap(), Some(String::new()));
    assert_eq!(
        effort_levels(json!([{"type":"toggle"}])).unwrap(),
        Some("none high".into())
    );
    let table = json!([{"openai":{"m":"","v":"low high"}}]);
    assert_eq!(
        efforts(
            table.clone(),
            json!("https://api.openai.com/v1"),
            "m".into()
        )
        .unwrap(),
        Some(vec![])
    );
    assert_eq!(
        efforts(table, json!("https://unknown.example/v1"), "m".into()).unwrap(),
        None
    );
}
