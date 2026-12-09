use proxy_store::{NewEvent, Store};
use serde_json::json;

#[test]
fn ereignisse_nach_art() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut s = Store::open(&dir.path().join("k.db")).expect("open");
    s.append(NewEvent::new(None, "a.eins", json!({"n": 1}))).expect("append");
    s.append(NewEvent::new(Some("t"), "b.zwei", json!({"n": 2}))).expect("append");
    s.append(NewEvent::new(None, "a.eins", json!({"n": 3}))).expect("append");
    let a = s.events_of_kind("a.eins").expect("kind");
    assert_eq!(a.len(), 2);
    assert!(a[0].seq < a[1].seq);
    assert!(a.iter().all(|e| e.kind == "a.eins"));
    assert_eq!(a[1].payload_value().expect("payload")["n"], 3);
    assert_eq!(s.events_of_kind("b.zwei").expect("kind").len(), 1);
    assert!(s.events_of_kind("gibt.es.nicht").expect("kind").is_empty());
    assert!(s.events_of_kind("a.%").expect("kind").is_empty());
    assert!(s.events_of_kind("a.ein_").expect("kind").is_empty());
    assert!(s.events_of_kind("x' OR '1'='1").expect("kind").is_empty());
    assert!(s.events_of_kind("").expect("kind").is_empty());
    assert_eq!(s.len().expect("len"), 3);
    s.verify_chain().expect("chain");
}
