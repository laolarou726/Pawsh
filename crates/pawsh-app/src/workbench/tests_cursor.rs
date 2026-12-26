//! Unit tests for active cursor CWD and WSL shell detection heuristics.

use super::*;

#[test]
fn wsl_detection_matches_program_and_subtitle() {
    assert!(is_wsl_shell_program(Some("wsl.exe"), None));
    assert!(is_wsl_shell_program(
        Some(r"C:\Windows\System32\wsl.exe"),
        None
    ));
    assert!(is_wsl_shell_program(Some("/usr/bin/wsl"), None));
    assert!(is_wsl_shell_program(None, Some("WSL · Ubuntu")));
    assert!(is_wsl_shell_program(Some("bash"), Some("WSL")));
    assert!(!is_wsl_shell_program(Some("pwsh.exe"), Some("PowerShell")));
    assert!(!is_wsl_shell_program(Some("/bin/zsh"), Some("Shell · zsh")));
}

#[test]
fn resolve_active_cursor_cwd_fallback_and_remote_isolation() {
    let osc: Arc<str> = Arc::from("/osc/dir");
    let os: Arc<str> = Arc::from("/os/dir");
    let hint: Arc<str> = Arc::from("/hint/dir");
    let home: Arc<str> = Arc::from("/home/user");
    let win_osc: Arc<str> = Arc::from(r"C:\Users\dev");
    let win_hint: Arc<str> = Arc::from(r"C:\Projects");

    // 1. Local fallback order: OSC -> OS -> prompt hint -> meta.cwd -> home
    assert_eq!(
        resolve_active_cursor_cwd(CursorCwdInputs {
            is_local: true,
            is_wsl_profile: false,
            in_nested_remote_command: false,
            osc_cwd: Some(&osc),
            os_cwd: Some(Arc::clone(&os)),
            prompt_cwd_hint: Some(Arc::clone(&hint)),
            meta_cwd: Some("/meta/dir"),
            home_cwd: Some(Arc::clone(&home)),
        })
        .as_deref(),
        Some("/osc/dir")
    );
    assert_eq!(
        resolve_active_cursor_cwd(CursorCwdInputs {
            is_local: true,
            is_wsl_profile: false,
            in_nested_remote_command: false,
            osc_cwd: None,
            os_cwd: Some(Arc::clone(&os)),
            prompt_cwd_hint: Some(Arc::clone(&hint)),
            meta_cwd: Some("/meta/dir"),
            home_cwd: Some(Arc::clone(&home)),
        })
        .as_deref(),
        Some("/os/dir")
    );
    assert_eq!(
        resolve_active_cursor_cwd(CursorCwdInputs {
            is_local: true,
            is_wsl_profile: false,
            in_nested_remote_command: false,
            osc_cwd: None,
            os_cwd: None,
            prompt_cwd_hint: None,
            meta_cwd: Some("/meta/dir"),
            home_cwd: Some(Arc::clone(&home)),
        })
        .as_deref(),
        Some("/meta/dir")
    );
    assert_eq!(
        resolve_active_cursor_cwd(CursorCwdInputs {
            is_local: true,
            is_wsl_profile: false,
            in_nested_remote_command: false,
            osc_cwd: None,
            os_cwd: None,
            prompt_cwd_hint: None,
            meta_cwd: None,
            home_cwd: Some(Arc::clone(&home)),
        })
        .as_deref(),
        Some("/home/user")
    );

    // 2. Local nested ssh/wsl subshell NEVER leaks host OSC/OS/meta/home CWD.
    assert_eq!(
        resolve_active_cursor_cwd(CursorCwdInputs {
            is_local: false,
            is_wsl_profile: false,
            in_nested_remote_command: true,
            osc_cwd: Some(&win_osc),
            os_cwd: Some(Arc::clone(&os)),
            prompt_cwd_hint: Some(Arc::clone(&win_hint)),
            meta_cwd: Some(r"C:\Users\dev"),
            home_cwd: Some(Arc::clone(&home)),
        }),
        None
    );
    assert_eq!(
        resolve_active_cursor_cwd(CursorCwdInputs {
            is_local: false,
            is_wsl_profile: false,
            in_nested_remote_command: true,
            osc_cwd: Some(&win_osc),
            os_cwd: None,
            prompt_cwd_hint: Some(Arc::clone(&hint)),
            meta_cwd: Some(r"C:\Users\dev"),
            home_cwd: None,
        })
        .as_deref(),
        Some("/hint/dir")
    );

    // 3. WSL profile accepts POSIX OSC CWD / POSIX hint but rejects Windows host CWD.
    assert_eq!(
        resolve_active_cursor_cwd(CursorCwdInputs {
            is_local: false,
            is_wsl_profile: true,
            in_nested_remote_command: false,
            osc_cwd: Some(&win_osc),
            os_cwd: None,
            prompt_cwd_hint: None,
            meta_cwd: Some(r"C:\Users\dev"),
            home_cwd: Some(Arc::clone(&home)),
        }),
        None
    );
    assert_eq!(
        resolve_active_cursor_cwd(CursorCwdInputs {
            is_local: false,
            is_wsl_profile: true,
            in_nested_remote_command: false,
            osc_cwd: Some(&osc),
            os_cwd: None,
            prompt_cwd_hint: None,
            meta_cwd: None,
            home_cwd: None,
        })
        .as_deref(),
        Some("/osc/dir")
    );

    // 4. Native remote SSH transport prefers OSC CWD, falling back to POSIX hint.
    assert_eq!(
        resolve_active_cursor_cwd(CursorCwdInputs {
            is_local: false,
            is_wsl_profile: false,
            in_nested_remote_command: false,
            osc_cwd: Some(&osc),
            os_cwd: None,
            prompt_cwd_hint: Some(Arc::clone(&hint)),
            meta_cwd: None,
            home_cwd: None,
        })
        .as_deref(),
        Some("/osc/dir")
    );
}
