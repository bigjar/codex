use super::agent;
use codex_model_provider::create_model_provider;
use codex_protocol::models::ManagedFileSystemPermissions;
use codex_protocol::models::PermissionProfile;
use codex_protocol::permissions::FileSystemAccessMode;
use codex_protocol::permissions::FileSystemSandboxEntry;
use codex_protocol::permissions::NetworkSandboxPolicy;
use codex_protocol::protocol::SandboxPolicy;
use core_test_support::responses::start_mock_server;
use core_test_support::test_codex::test_codex;
use pretty_assertions::assert_eq;
use std::sync::Arc;
use tempfile::TempDir;

#[tokio::test]
async fn consolidation_uses_canonical_parent_enforcement() -> anyhow::Result<()> {
    let server = start_mock_server().await;
    let home = Arc::new(TempDir::new()?);
    let test = test_codex()
        .with_home(home)
        .build_with_auto_env(&server)
        .await?;
    let provider = create_model_provider(
        test.config.model_provider.clone(),
        Some(test.thread_manager.auth_manager()),
    );

    let root = crate::memory_root(&test.config.codex_home);
    let managed_worker_policy = SandboxPolicy::WorkspaceWrite {
        writable_roots: vec![root.clone()],
        network_access: false,
        exclude_tmpdir_env_var: true,
        exclude_slash_tmp: true,
    };

    for (parent_permission_profile, expected_permission_profile) in [
        (PermissionProfile::Disabled, PermissionProfile::Disabled),
        (
            PermissionProfile::External {
                network: NetworkSandboxPolicy::Restricted,
            },
            PermissionProfile::External {
                network: NetworkSandboxPolicy::Restricted,
            },
        ),
        (
            PermissionProfile::Managed {
                file_system: ManagedFileSystemPermissions::Unrestricted,
                network: NetworkSandboxPolicy::Enabled,
            },
            PermissionProfile::from_legacy_sandbox_policy_for_cwd(
                &managed_worker_policy,
                root.as_path(),
            ),
        ),
    ] {
        let agent_config =
            agent::get_config(&test.config, parent_permission_profile, provider.as_ref())
                .expect("agent config should be created");

        assert_eq!(
            agent_config.permissions.permission_profile(),
            &expected_permission_profile
        );
    }

    test.codex.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn consolidation_host_override_preserves_restricted_reads_and_rejects_escape_hatches()
-> anyhow::Result<()> {
    let server = start_mock_server().await;
    let home = Arc::new(TempDir::new()?);
    let test = test_codex()
        .with_home(home)
        .build_with_auto_env(&server)
        .await?;
    let provider = create_model_provider(
        test.config.model_provider.clone(),
        Some(test.thread_manager.auth_manager()),
    );
    let root = crate::memory_root(&test.config.codex_home);
    let profile = PermissionProfile::Managed {
        file_system: ManagedFileSystemPermissions::Restricted {
            entries: vec![FileSystemSandboxEntry::new(
                root.clone().into(),
                FileSystemAccessMode::Write,
            )],
            glob_scan_max_depth: None,
        },
        network: NetworkSandboxPolicy::Restricted,
    };
    let parent = test.config.permissions.effective_permission_profile();
    let agent_config = agent::get_config_with_permission_profile(
        &test.config,
        parent.clone(),
        provider.as_ref(),
        Some(&profile),
    )
    .expect("restricted host override accepted");
    assert_eq!(agent_config.permissions.permission_profile(), &profile);
    let (fs, network) = agent_config
        .permissions
        .permission_profile()
        .to_runtime_permissions();
    assert_eq!(network, NetworkSandboxPolicy::Restricted);
    assert!(
        fs.can_read_local_path_with_cwd(root.join("memory_summary.md").as_path(), root.as_path())
    );
    assert!(fs.can_write_local_path_with_cwd(root.join("MEMORY.md").as_path(), root.as_path()));
    assert!(!fs.can_read_local_path_with_cwd(
        test.config.codex_home.join("auth.json").as_path(),
        root.as_path()
    ));
    assert!(!fs.can_read_local_path_with_cwd(test.config.cwd.as_path(), root.as_path()));

    for invalid in [
        PermissionProfile::Disabled,
        PermissionProfile::External {
            network: NetworkSandboxPolicy::Restricted,
        },
        PermissionProfile::Managed {
            file_system: ManagedFileSystemPermissions::Unrestricted,
            network: NetworkSandboxPolicy::Restricted,
        },
        PermissionProfile::Managed {
            file_system: ManagedFileSystemPermissions::Restricted {
                entries: vec![],
                glob_scan_max_depth: None,
            },
            network: NetworkSandboxPolicy::Enabled,
        },
    ] {
        assert!(
            agent::get_config_with_permission_profile(
                &test.config,
                parent.clone(),
                provider.as_ref(),
                Some(&invalid)
            )
            .is_none()
        );
    }
    test.codex.shutdown_and_wait().await?;
    Ok(())
}
