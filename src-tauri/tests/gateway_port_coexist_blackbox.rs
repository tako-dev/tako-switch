//! Regression tests for local gateway port coexistence with third-party loopback
//! gateways (e.g. local magpie) and client configuration resync behavior.

use std::fs;

use tako_switch_lib::adapters::codex::CodexAdapter;
use tako_switch_lib::adapters::{AppMode, DesktopAppAdapter};
use tako_switch_lib::agy_proxy::{
    active_gateway_port, codex_managed_proxy_base_url, gateway_endpoint_path,
    sync_active_gateway_port,
};
use tako_switch_lib::config::{save_switch_auth, AppPaths};

#[test]
fn gateway_resync_retries_after_client_write_failure_and_uses_fallback_port() {
    let tmp = tempfile::TempDir::new().unwrap();
    let paths = AppPaths::for_test(tmp.path());
    save_switch_auth(&paths, Some("cr_test_key"), Some("1"), Some("oauth")).unwrap();

    // Active gateway port fell back to 18420; persist the endpoint file so test-mode
    // ensure_gateway_service agrees with the selected port.
    let endpoint_path = gateway_endpoint_path(&paths);
    fs::create_dir_all(endpoint_path.parent().unwrap()).unwrap();
    fs::write(&endpoint_path, r#"{"port":18420}"#).unwrap();
    assert_eq!(sync_active_gateway_port(&paths), 18420);
    assert_eq!(active_gateway_port(), 18420);

    // Codex is in Tako mode but still points at the old 18419 port (magpie's port).
    let codex_dir = &paths.codex_dir;
    fs::create_dir_all(codex_dir).unwrap();
    let codex_config = codex_dir.join("config.toml");
    fs::write(
        &codex_config,
        "model_provider = \"openai\"\nopenai_base_url = \"http://127.0.0.1:18419/codex-managed/v1\"\n",
    )
    .unwrap();
    assert_eq!(CodexAdapter.read_mode(&paths), AppMode::Tako);

    // Round 1: the client refuses the write (simulated by a read-only config directory on Unix).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let original = fs::metadata(codex_dir).unwrap().permissions();
        let mut readonly = original.clone();
        readonly.set_mode(0o555);
        fs::set_permissions(codex_dir, readonly).unwrap();

        tako_switch_lib::resync_gateway_client_configs_to_active_port(&paths);

        fs::set_permissions(codex_dir, original).unwrap();
        let still_old = fs::read_to_string(&codex_config).unwrap();
        assert!(
            still_old.contains("127.0.0.1:18419"),
            "write refusal must leave the old config intact: {still_old}"
        );
    }

    // Round 2 (port unchanged): mismatch is still detected and the client is updated to 18420.
    tako_switch_lib::resync_gateway_client_configs_to_active_port(&paths);
    let updated = fs::read_to_string(&codex_config).unwrap();
    assert!(
        updated.contains(&codex_managed_proxy_base_url()),
        "got: {updated}"
    );
    assert!(
        updated.contains("http://127.0.0.1:18420/codex-managed/v1"),
        "got: {updated}"
    );
    assert!(!updated.contains("127.0.0.1:18419"), "got: {updated}");

    // Even if a client is reset back to the old port while the active port stays 18420,
    // the next resync round still repairs it (no dependence on a port-number transition).
    fs::write(
        &codex_config,
        "model_provider = \"openai\"\nopenai_base_url = \"http://127.0.0.1:18419/codex-managed/v1\"\n",
    )
    .unwrap();
    tako_switch_lib::resync_gateway_client_configs_to_active_port(&paths);
    let repaired = fs::read_to_string(&codex_config).unwrap();
    assert!(
        repaired.contains("http://127.0.0.1:18420/codex-managed/v1"),
        "got: {repaired}"
    );
    assert!(!repaired.contains("127.0.0.1:18419"), "got: {repaired}");
}
