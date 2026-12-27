use crate::host_group::*;
use pawsh_plugin_api::{
    CommandExecutionContext, CommandExecutionInterceptor, CommandInterceptDecision, GuardSeverity,
};
use pawsh_ssh::{EnvironmentPreset, SshProfile};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::watch;

use pawsh_ssh::SshEnvironmentTag;
use std::sync::atomic::AtomicUsize;

fn sample_member(name: &str, host: &str, env: HostEnvTier, live: bool) -> HostGroupMember {
    HostGroupMember {
        profile_id: format!("id-{name}"),
        name: name.to_string(),
        host: host.to_string(),
        port: 22,
        username: "ops".to_string(),
        group: Some("Prod-Web".to_string()),
        env_tier: env,
        has_live_session: live,
        profile: None,
    }
}

#[test]
fn discovers_ssh_host_groups_and_infers_env_tiers() {
    let mut p1 = SshProfile::new("web-01", "10.0.1.10", "deploy");
    p1.group = Some("Production".to_string());
    p1.environment = Some(SshEnvironmentTag::from_preset(
        EnvironmentPreset::Production,
    ));

    let mut p2 = SshProfile::new("stg-api-01", "10.0.2.10", "deploy");
    p2.group = Some("Staging".to_string());

    let mut p3 = SshProfile::new("dev-box", "10.0.3.10", "dev");
    p3.group = None;

    let groups = discover_host_groups(&[p1, p2, p3], None);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].group_name, "Production");
    assert_eq!(groups[0].prod_count(), 1);
    assert_eq!(groups[1].group_name, "Staging");
    assert_eq!(groups[1].staging_count(), 1);
    assert_eq!(groups[2].group_name, UNGROUPED_HOST_GROUP);
}

#[test]
fn prod_staging_guard_and_interceptor_enforce_confirmation_and_blocking() {
    struct BlockingInterceptor;
    impl CommandExecutionInterceptor for BlockingInterceptor {
        fn evaluate(&self, ctx: &CommandExecutionContext) -> CommandInterceptDecision {
            if ctx.command.contains("forbidden") {
                CommandInterceptDecision::Block {
                    rule_id: "policy.block".to_string(),
                    reason: "Forbidden by policy".to_string(),
                    severity: GuardSeverity::Critical,
                }
            } else {
                CommandInterceptDecision::Allow
            }
        }
    }

    let prod_hosts = vec![sample_member("prod-1", "10.0.1.1", HostEnvTier::Prod, true)];
    let assess = assess_host_group_execution("uptime", &prod_hosts, None);
    assert_eq!(assess.prod_host_count, 1);
    assert!(assess.requires_checkbox_confirm);
    assert_eq!(assess.required_typed_phrase.as_deref(), Some("PROD"));

    // Fails without checkbox
    assert_eq!(
        validate_preflight_confirmation("uptime", &prod_hosts, &assess, false, "PROD"),
        Err(HostGroupGuardError::CheckboxConfirmationRequired)
    );
    // Fails with wrong typed phrase
    assert_eq!(
        validate_preflight_confirmation("uptime", &prod_hosts, &assess, true, "DEV"),
        Err(HostGroupGuardError::TypedConfirmationMismatch {
            expected: "PROD".to_string()
        })
    );
    // Succeeds ONLY when checkbox AND typed "PROD" match
    validate_preflight_confirmation("uptime", &prod_hosts, &assess, true, "prod")
        .expect("confirmed PROD run should pass");

    // Staging requires "STAGING"
    let stg_hosts = vec![sample_member(
        "stg-1",
        "10.0.2.1",
        HostEnvTier::Staging,
        false,
    )];
    let assess_stg = assess_host_group_execution("systemctl restart app", &stg_hosts, None);
    assert_eq!(assess_stg.hazard_level, SnippetHazardLevel::Dangerous);
    assert_eq!(assess_stg.required_typed_phrase.as_deref(), Some("STAGING"));
    validate_preflight_confirmation(
        "systemctl restart app",
        &stg_hosts,
        &assess_stg,
        true,
        "STAGING",
    )
    .expect("confirmed STAGING run should pass");

    // Policy interceptor block cannot be bypassed even with checkbox + phrase
    let dev_hosts = vec![sample_member("dev-1", "10.0.3.1", HostEnvTier::Dev, true)];
    let blocked =
        assess_host_group_execution("run forbidden op", &dev_hosts, Some(&BlockingInterceptor));
    assert!(matches!(
        validate_preflight_confirmation("run forbidden op", &dev_hosts, &blocked, true, "PROD"),
        Err(HostGroupGuardError::BlockedByPolicy(_))
    ));
}

#[tokio::test]
async fn concurrent_execution_aggregates_redacts_retries_failed_and_cancels_cleanly() {
    struct DropDec(Arc<AtomicUsize>);
    impl Drop for DropDec {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::AcqRel);
        }
    }

    struct MockBackend {
        in_flight: Arc<AtomicUsize>,
        max_seen: Arc<AtomicUsize>,
        slow_host: Option<String>,
    }

    impl HostExecBackend for MockBackend {
        fn exec_on_host<'a>(
            &'a self,
            member: &'a HostGroupMember,
            _command: &'a str,
            _timeout: Duration,
            mut cancel_rx: watch::Receiver<bool>,
        ) -> Pin<Box<dyn Future<Output = BackendHostOutcome> + Send + 'a>> {
            let in_flight = Arc::clone(&self.in_flight);
            let max_seen = Arc::clone(&self.max_seen);
            let slow_host = self.slow_host.clone();
            Box::pin(async move {
                let cur = in_flight.fetch_add(1, Ordering::AcqRel) + 1;
                max_seen.fetch_max(cur, Ordering::AcqRel);
                let _dec = DropDec(in_flight);

                if slow_host.as_deref() == Some(member.name.as_str()) {
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_secs(5)) => {}
                        () = wait_cancelled(&mut cancel_rx) => {
                            return BackendHostOutcome {
                                reused_live_session: false,
                                exit_code: None,
                                stdout: Vec::new(),
                                stderr: Vec::new(),
                                timed_out: false,
                                error_message: Some("Cancelled".to_string()),
                            };
                        }
                    }
                } else {
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }

                if member.name == "fail-host" {
                    BackendHostOutcome {
                        reused_live_session: false,
                        exit_code: Some(1),
                        stdout: Vec::new(),
                        stderr: b"permission denied".to_vec(),
                        timed_out: false,
                        error_message: None,
                    }
                } else {
                    BackendHostOutcome {
                        reused_live_session: member.has_live_session,
                        exit_code: Some(0),
                        stdout: format!(
                            "host={} token=ghp_1234567890abcdefghij1234567890",
                            member.name
                        )
                        .into_bytes(),
                        stderr: Vec::new(),
                        timed_out: false,
                        error_message: None,
                    }
                }
            })
        }
    }

    let members = vec![
        sample_member("ok-1", "10.0.0.1", HostEnvTier::Dev, true),
        sample_member("ok-2", "10.0.0.2", HostEnvTier::Dev, false),
        sample_member("fail-host", "10.0.0.3", HostEnvTier::Dev, false),
        sample_member("ok-3", "10.0.0.4", HostEnvTier::Dev, true),
    ];
    let plan = HostGroupExecutionPlan {
        snippet_id: "s1".to_string(),
        snippet_title: "Check Env".to_string(),
        group_name: "Dev".to_string(),
        rendered_command: "env".to_string(),
        members,
        max_concurrency: 2,
        per_host_timeout: Duration::from_secs(10),
        redact_output: true,
    };
    let tracker = Arc::new(HostGroupRunTracker::new(1, plan));
    let backend = Arc::new(MockBackend {
        in_flight: Arc::new(AtomicUsize::new(0)),
        max_seen: Arc::new(AtomicUsize::new(0)),
        slow_host: None,
    });

    run_host_group_plan(Arc::clone(&tracker), backend.clone()).await;

    let snap = tracker.snapshot();
    assert!(snap.is_finished());
    assert_eq!(snap.succeeded_count(), 3);
    assert_eq!(snap.failed_count(), 1);
    assert!(
        backend.max_seen.load(Ordering::Acquire) <= 2,
        "concurrency must stay bounded to 2"
    );
    // Verify P1.5 secret redaction scrubbed GitHub PAT!
    assert!(snap.total_redacted_secrets() >= 3);
    assert!(
        snap.results
            .iter()
            .all(|r| !r.stdout.contains("ghp_1234567890"))
    );

    // Search filter + Markdown & JSON report generation
    let failed_only = filter_host_results(&snap, "permission", HostResultFilter::Failed);
    assert_eq!(failed_only.len(), 1);
    assert_eq!(failed_only[0].1.host_name, "fail-host");
    let md = format_run_report_markdown(&snap);
    assert!(md.contains("Check Env"));
    assert!(md.contains("fail-host"));
    let json_report = format_run_report_json(&snap).expect("json report");
    assert!(json_report.contains("fail-host"));

    // Retry Failed targets ONLY `fail-host`
    let retry_plan = tracker.retry_failed_plan().expect("retry plan");
    assert_eq!(retry_plan.members.len(), 1);
    assert_eq!(retry_plan.members[0].name, "fail-host");

    // Cancellation test
    let cancel_plan = HostGroupExecutionPlan {
        snippet_id: "s2".to_string(),
        snippet_title: "Slow".to_string(),
        group_name: "Dev".to_string(),
        rendered_command: "sleep 60".to_string(),
        members: vec![sample_member("slow-1", "10.0.0.9", HostEnvTier::Dev, false)],
        max_concurrency: 1,
        per_host_timeout: Duration::from_secs(30),
        redact_output: true,
    };
    let cancel_tracker = Arc::new(HostGroupRunTracker::new(2, cancel_plan));
    let slow_backend = Arc::new(MockBackend {
        in_flight: Arc::new(AtomicUsize::new(0)),
        max_seen: Arc::new(AtomicUsize::new(0)),
        slow_host: Some("slow-1".to_string()),
    });
    let runner = tokio::spawn(run_host_group_plan(
        Arc::clone(&cancel_tracker),
        slow_backend,
    ));
    tokio::time::sleep(Duration::from_millis(25)).await;
    cancel_tracker.cancel();
    runner.await.expect("cancel runner finishes promptly");
    let csnap = cancel_tracker.snapshot();
    assert!(csnap.cancelled);
    assert_eq!(csnap.results[0].status, HostExecStatus::Cancelled);
}
