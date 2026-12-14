#[path = "../build_support/ca_config.rs"]
mod ca_config;
#[path = "../build_support/kata_config.rs"]
mod kata_config;

#[test]
fn repository_kata_file_is_valid() {
    let names = kata_config::parse(include_str!("../kata.yaml")).unwrap();
    assert_eq!(names.len(), 42);
    let mut seen = std::collections::HashSet::new();
    for name in names {
        let kata_config::Name::Pair(key, label) = name else {
            panic!("missing Japanese label");
        };
        assert!(seen.insert(key.to_ascii_lowercase()));
        if key == "Tawata no Sai" {
            assert_eq!(label, "多和田の釵");
        }
    }
    assert!(seen.contains("tawata no sai"));
    assert!(!seen.contains("tawata no passai"));
}

#[test]
fn repository_ca_bundle_is_valid() {
    let normalized = ca_config::parse_pem_bundle(include_str!("../certs/ca-roots.pem")).unwrap();
    assert!(normalized.contains("-----BEGIN CERTIFICATE-----"));
}
