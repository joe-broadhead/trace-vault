use tv_domain::encoding::canonical_json_bytes;
use tv_domain::hash::ContentHash;
use tv_domain::ids::DeterministicId;

#[test]
fn identity_stable_under_key_reorder() {
    let a = serde_json::json!({"b":1,"a":2,"nested":{"z":1,"y":2}});
    let b = serde_json::json!({"nested":{"y":2,"z":1},"a":2,"b":1});
    assert_eq!(
        ContentHash::sha256_bytes(&canonical_json_bytes(&a).unwrap()),
        ContentHash::sha256_bytes(&canonical_json_bytes(&b).unwrap())
    );
}

#[test]
fn deterministic_ids_never_empty() {
    for i in 0..50 {
        let id = DeterministicId::from_parts("t", &[&i.to_string(), "x"]);
        assert!(!id.as_str().is_empty());
        assert!(id.as_str().len() < 128);
    }
}
