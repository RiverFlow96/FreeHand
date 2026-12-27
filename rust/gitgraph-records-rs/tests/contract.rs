use gitgraph_records_rs::port::*;
use serde_json::json;

#[test]
fn commits_keep_parent_order_and_literal_subject() {
    let oid = "a".repeat(40);
    let one = "b".repeat(40);
    let two = "c".repeat(64);
    let raw = format!("{oid}\0{one} {two}\0-1\0Ana😀\0feature\t<script>\0");
    let out = parse_commit_records(raw).unwrap();
    assert_eq!(
        out["commits"][0],
        json!({"oid":oid,"parents":[one,two],"time":-1,"author":"Ana😀","subject":"feature\t<script>"})
    );
}
#[test]
fn invalid_and_unicode() {
    assert_eq!(
        parse_commit_records("".into()).unwrap(),
        json!({"commits":[]})
    );
    assert_eq!(
        parse_commit_records("bad\0".into()).unwrap(),
        json!({"error":"Invalid Git history records."})
    );
    let raw = format!(
        "{}\0\0١٢٣\0{}\0{}\0",
        "a".repeat(40),
        "😀".repeat(501),
        "文".repeat(2001)
    );
    let out = parse_commit_records(raw).unwrap();
    assert_eq!(out["commits"][0]["time"], 123);
    assert_eq!(out["commits"][0]["author"], "😀".repeat(500));
    assert_eq!(out["commits"][0]["subject"], "文".repeat(2000));
    assert_eq!(
        parse_ref_record("a\tb\tc\td\te\t".into()).unwrap(),
        json!({"fields":["a","b","c","d","e",""]})
    );
    assert_eq!(
        parse_ref_record("a\t".into()).unwrap(),
        json!({"error":"Invalid Git ref data."})
    );
}
