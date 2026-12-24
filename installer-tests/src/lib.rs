#![allow(dead_code)]
#[path="../../src/update_data.rs"] mod update_data;
#[path="../../src/installer_data.rs"] mod installer_data;

// Opt-in integration smoke against saved unauthenticated GitHub metadata.
#[test]
fn actual_latest_contract_if_provided() {
    let Some(path) = std::env::var_os("HADAL_RELEASE_METADATA") else { return };
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(path).expect("release metadata")).expect("JSON response");
    let release = update_data::latest(&json, update_data::Version([0,0,0,0])).expect("public stable release contract").expect("at least one release");
    assert!(release.size > 0);
    assert_eq!(json["tag_name"].as_str().unwrap(), release.version.tag());
    assert_eq!(update_data::latest(&json, release.version), Ok(None));
    if let Some(path) = std::env::var_os("HADAL_UPDATE_BUNDLE") {
        let bytes = std::fs::read(path).expect("downloaded release archive");
        assert_eq!(bytes.len() as u64, release.size);
        assert_eq!(update_data::entries(&bytes).expect("release archive parses").len(), update_data::FILES.len());
    }
}
#[path="../../src/shortcut_data.rs"] mod shortcut_data;

#[path="../../src/runtime_ownership_data.rs"] mod runtime_ownership_data;

#[path="../../src/release_signature_data.rs"] mod release_signature_data;
