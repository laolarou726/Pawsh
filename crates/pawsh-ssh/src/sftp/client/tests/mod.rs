mod pipeline;

use super::helpers::{
    ProgressThrottle, build_sftp_upload_plan, collect_sftp_path_ops, is_remote_absolute,
    is_remote_root, normalize_remote_input, remote_parent_dir, sort_dir_entries,
    starts_with_ascii_case_insensitive, trim_trailing_remote_slashes,
};
use super::*;
use crate::sftp::protocol::{
    FileAttributes, PacketReader, PacketWriter, SSH_FX_OK, SSH_FXF_CREAT, SSH_FXF_TRUNC,
    SSH_FXF_WRITE, SSH_FXP_ATTRS, SSH_FXP_CLOSE, SSH_FXP_HANDLE, SSH_FXP_LSTAT, SSH_FXP_MKDIR,
    SSH_FXP_NAME, SSH_FXP_OPEN, SSH_FXP_REALPATH, SSH_FXP_STAT, SSH_FXP_STATUS, SSH_FXP_VERSION,
    SSH_FXP_WRITE, read_packet, write_packet,
};
use crate::sftp::{SftpDirEntry, SftpError, SftpFileKind, SftpMetadata, TransferCancelToken};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[test]
fn validate_sftp_entry_name_rejects_traversal_and_separators() {
    validate_sftp_entry_name("report.txt").unwrap();
    validate_sftp_entry_name(".bashrc").unwrap();
    validate_sftp_entry_name("my file (1).tar.gz").unwrap();

    for bad in [
        "",
        ".",
        "..",
        "../escape",
        "sub/file",
        "sub\\file",
        "..\\escape",
        "bad\0name",
        "/etc/passwd",
        "\\Windows\\System32",
    ] {
        assert!(
            validate_sftp_entry_name(bad).is_err(),
            "expected unsafe name {bad:?} to be rejected"
        );
    }
    #[cfg(windows)]
    {
        assert!(validate_sftp_entry_name("C:evil.txt").is_err());
    }
}

#[test]
fn remote_path_helpers_handle_posix_and_windows_drive_paths() {
    assert_eq!(normalize_remote_input("  /var/www/  "), "/var/www/");
    assert_eq!(
        normalize_remote_input(r"C:\Users\alice\"),
        "C:/Users/alice/"
    );
    assert_eq!(normalize_remote_input(r"/C:\temp\a"), "/C:/temp/a");

    assert!(is_remote_absolute("/srv/app"));
    assert!(is_remote_absolute("C:/Users"));
    assert!(is_remote_absolute("/C:/Users"));
    assert!(!is_remote_absolute("relative/dir"));
    assert!(!is_remote_absolute("~/drops"));

    assert!(is_remote_root("/"));
    assert!(is_remote_root("C:"));
    assert!(is_remote_root("C:/"));
    assert!(is_remote_root("/C:"));
    assert!(is_remote_root("/C:/"));
    assert!(!is_remote_root("/srv"));
    assert!(!is_remote_root("C:/Users"));
    assert!(!is_remote_root("/C:/Users"));

    assert_eq!(trim_trailing_remote_slashes("/"), "/");
    assert_eq!(trim_trailing_remote_slashes("/a/b///"), "/a/b");
    assert_eq!(trim_trailing_remote_slashes("C:"), "C:/");
    assert_eq!(trim_trailing_remote_slashes("C:/"), "C:/");
    assert_eq!(trim_trailing_remote_slashes("C:/foo/bar/"), "C:/foo/bar");
    assert_eq!(trim_trailing_remote_slashes("/C:"), "/C:/");
    assert_eq!(trim_trailing_remote_slashes("/C:/"), "/C:/");
    assert_eq!(trim_trailing_remote_slashes("/C:/foo/"), "/C:/foo");

    assert_eq!(remote_parent_dir("/"), None);
    assert_eq!(remote_parent_dir("/srv"), Some("/".to_string()));
    assert_eq!(
        remote_parent_dir("/srv/app/sub"),
        Some("/srv/app".to_string())
    );
    assert_eq!(remote_parent_dir("C:/"), None);
    assert_eq!(remote_parent_dir("C:/Users"), Some("C:/".to_string()));
    assert_eq!(
        remote_parent_dir("C:/Users/alice"),
        Some("C:/Users".to_string())
    );
    assert_eq!(remote_parent_dir("/C:/"), None);
    assert_eq!(remote_parent_dir("/C:/Users"), Some("/C:/".to_string()));
    assert_eq!(
        remote_parent_dir("/C:/Users/alice"),
        Some("/C:/Users".to_string())
    );
}

#[test]
fn upload_plan_handles_dirs_depth_dedup_symlinks_and_cancel() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pawsh-sftp-plan-{}-{nanos}", std::process::id()));
    let nested = dir.join("nested");
    let empty = dir.join("empty_sub");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir_all(&empty).unwrap();
    std::fs::write(dir.join("a.txt"), b"hello").unwrap();
    std::fs::write(nested.join("b.bin"), vec![1u8; 1024]).unwrap();

    let cancel = TransferCancelToken::new();
    let plan = build_sftp_upload_plan(std::slice::from_ref(&dir), &cancel).unwrap();
    assert_eq!(plan.total_files, 2);
    assert_eq!(plan.total_dirs, 3);
    assert_eq!(plan.total_bytes, 5 + 1024);
    assert_eq!(
        plan.first_item_name,
        dir.file_name().unwrap().to_string_lossy()
    );

    // Passing the same directory twice deduplicates via canonical path tracking.
    let dup_plan = build_sftp_upload_plan(&[dir.clone(), dir.clone()], &cancel).unwrap();
    assert_eq!(dup_plan.total_files, 2);
    assert_eq!(dup_plan.total_dirs, 3);

    // Depth limit skips overly nested directories without failing.
    let mut ops = Vec::new();
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut dirs_count = 0usize;
    let mut first = String::new();
    let mut visited = HashSet::new();
    collect_sftp_path_ops(
        &dir,
        MAX_SFTP_UPLOAD_DEPTH + 1,
        &cancel,
        &mut visited,
        &mut ops,
        &mut bytes,
        &mut files,
        &mut dirs_count,
        &mut first,
    )
    .unwrap();
    assert!(ops.is_empty());

    // Pre-cancelled token aborts immediately.
    let cancelled = TransferCancelToken::new();
    cancelled.cancel();
    assert!(matches!(
        build_sftp_upload_plan(std::slice::from_ref(&dir), &cancelled),
        Err(SftpError::Cancelled)
    ));

    // On Unix, verify top-level symlink resolves once while nested symlinks are skipped.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside =
            std::env::temp_dir().join(format!("pawsh-sftp-sym-{}-{nanos}.txt", std::process::id()));
        std::fs::write(&outside, b"symlinked").unwrap();
        let top_link = dir.join("top_link.txt");
        let nested_link = nested.join("skip_me.txt");
        symlink(&outside, &top_link).unwrap();
        symlink(&outside, &nested_link).unwrap();

        let sym_plan = build_sftp_upload_plan(&[top_link, nested], &cancel).unwrap();
        assert_eq!(sym_plan.total_files, 2); // top_link.txt + b.bin; nested skip_me.txt skipped
        let _ = std::fs::remove_file(&outside);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn strict_mock_sftp_resolves_target_ensures_parents_uploads_batch_and_cancels() {
    use crate::sftp::protocol::{EXT_POSIX_RENAME, SSH_FX_NO_SUCH_FILE, SSH_FXP_INIT};

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base =
        std::env::temp_dir().join(format!("pawsh-sftp-strict-{}-{nanos}", std::process::id()));
    let remote_root = base.join("remote");
    let local_root = base.join("local");
    let sub_dir = local_root.join("pkg").join("nested");
    let empty_dir = local_root.join("pkg").join("empty");
    std::fs::create_dir_all(&remote_root).unwrap();
    std::fs::create_dir_all(&sub_dir).unwrap();
    std::fs::create_dir_all(&empty_dir).unwrap();
    std::fs::write(local_root.join("single.txt"), b"root-file").unwrap();
    std::fs::write(local_root.join("zero.txt"), b"").unwrap();
    std::fs::write(sub_dir.join("big.bin"), vec![0x5Au8; 80_000]).unwrap();
    std::fs::write(remote_root.join("existing_file"), b"not-a-dir").unwrap();

    let (client_stream, mut server_stream) = tokio::io::duplex(128 * 1024);
    let srv_root = remote_root.clone();
    let srv_task = tokio::spawn(async move {
        let status_pkt = |req_id: u32, code: u32, msg: &str| {
            let mut w = PacketWriter::new(SSH_FXP_STATUS);
            w.write_u32(req_id);
            w.write_u32(code);
            w.write_str(msg);
            w.write_str("");
            w.finish()
        };
        let init = read_packet(&mut server_stream).await.unwrap();
        assert_eq!(init.packet_type, SSH_FXP_INIT);
        let mut ver = PacketWriter::new(SSH_FXP_VERSION);
        ver.write_u32(3);
        ver.write_str(EXT_POSIX_RENAME);
        ver.write_str("1");
        write_packet(&mut server_stream, &ver.finish())
            .await
            .unwrap();

        let resolve = |p: &str| -> PathBuf {
            let trimmed = p.trim_start_matches('/');
            if trimmed.is_empty() || trimmed == "." {
                srv_root.clone()
            } else {
                srv_root.join(trimmed)
            }
        };

        let mut handles: HashMap<Vec<u8>, PathBuf> = HashMap::new();
        let mut next_h = 1u32;

        while let Ok(pkt) = read_packet(&mut server_stream).await {
            let mut r = PacketReader::new(&pkt.payload);
            let Ok(req_id) = r.read_u32() else { break };
            let reply = match pkt.packet_type {
                SSH_FXP_REALPATH => {
                    let p = r.read_str().unwrap_or_default();
                    if p == "." || p.is_empty() {
                        let home = "/home/tester";
                        let mut w = PacketWriter::new(SSH_FXP_NAME);
                        w.write_u32(req_id);
                        w.write_u32(1);
                        w.write_str(home);
                        w.write_str(home);
                        w.write_attrs(&FileAttributes::default());
                        w.finish()
                    } else {
                        let real = resolve(&p);
                        if real.exists() {
                            let norm = if p.starts_with('/') {
                                p
                            } else {
                                format!("/{p}")
                            };
                            let mut w = PacketWriter::new(SSH_FXP_NAME);
                            w.write_u32(req_id);
                            w.write_u32(1);
                            w.write_str(&norm);
                            w.write_str(&norm);
                            w.write_attrs(&FileAttributes::default());
                            w.finish()
                        } else {
                            status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "no such file")
                        }
                    }
                }
                SSH_FXP_STAT | SSH_FXP_LSTAT => {
                    let p = r.read_str().unwrap_or_default();
                    match std::fs::metadata(resolve(&p)) {
                        Ok(meta) => {
                            let mode = if meta.is_dir() { 0o040755 } else { 0o100644 };
                            let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                            w.write_u32(req_id);
                            w.write_attrs(&FileAttributes {
                                size: Some(meta.len()),
                                permissions: Some(mode),
                                ..Default::default()
                            });
                            w.finish()
                        }
                        Err(e) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                    }
                }
                SSH_FXP_MKDIR => {
                    let p = r.read_str().unwrap_or_default();
                    let _ = r.read_attrs();
                    // Strict non-recursive mkdir: fails if parent directory does not exist.
                    match std::fs::create_dir(resolve(&p)) {
                        Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                        Err(e) => status_pkt(req_id, 4, &e.to_string()),
                    }
                }
                SSH_FXP_OPEN => {
                    let p = r.read_str().unwrap_or_default();
                    let pflags = r.read_u32().unwrap_or(0);
                    let _ = r.read_attrs();
                    let path = resolve(&p);
                    // Strict open: never auto-creates parent directories.
                    let res = std::fs::OpenOptions::new()
                        .create((pflags & SSH_FXF_CREAT) != 0)
                        .write((pflags & SSH_FXF_WRITE) != 0)
                        .truncate((pflags & SSH_FXF_TRUNC) != 0)
                        .open(&path);
                    match res {
                        Ok(_) => {
                            let h = next_h.to_be_bytes().to_vec();
                            next_h += 1;
                            handles.insert(h.clone(), path);
                            let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                            w.write_u32(req_id);
                            w.write_bytes(&h);
                            w.finish()
                        }
                        Err(e) => status_pkt(req_id, 4, &e.to_string()),
                    }
                }
                SSH_FXP_WRITE => {
                    let h = r.read_bytes().unwrap_or_default();
                    let offset = r.read_u64().unwrap_or(0);
                    let data = r.read_bytes().unwrap_or_default();
                    if let Some(path) = handles.get(&h) {
                        use std::io::{Seek, SeekFrom, Write};
                        match std::fs::OpenOptions::new().write(true).open(path).and_then(
                            |mut f| {
                                f.seek(SeekFrom::Start(offset))?;
                                f.write_all(&data)
                            },
                        ) {
                            Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                            Err(e) => status_pkt(req_id, 4, &e.to_string()),
                        }
                    } else {
                        status_pkt(req_id, 4, "bad handle")
                    }
                }
                SSH_FXP_CLOSE => {
                    let h = r.read_bytes().unwrap_or_default();
                    handles.remove(&h);
                    status_pkt(req_id, SSH_FX_OK, "ok")
                }
                _ => status_pkt(req_id, 8, "unsupported"),
            };
            if write_packet(&mut server_stream, &reply).await.is_err() {
                break;
            }
        }
    });

    let client = SftpClient::from_stream(client_stream).await.unwrap();

    // Target directory resolution
    assert_eq!(
        client
            .resolve_target_directory(Some("~"), "/fallback")
            .await,
        "/home/tester"
    );
    assert_eq!(
        client
            .resolve_target_directory(Some("~/drops/new"), "/fallback")
            .await,
        "/home/tester/drops/new"
    );
    assert_eq!(
        client.resolve_target_directory(None, "~").await,
        "/home/tester"
    );
    assert_eq!(
        client.resolve_target_directory(None, "rel/uploads/").await,
        "/home/tester/rel/uploads"
    );
    assert_eq!(
        client
            .resolve_target_directory(Some("   "), "/deep/missing/target/")
            .await,
        "/deep/missing/target"
    );

    // Upload into non-existent nested remote target with strict non-recursive mkdir.
    let cancel = TransferCancelToken::new();
    let mut updates = Vec::new();
    let summary = client
        .upload_paths(
            &[
                local_root.join("single.txt"),
                local_root.join("zero.txt"),
                local_root.join("pkg"),
            ],
            "/deep/missing/target",
            &cancel,
            |p| updates.push(p),
        )
        .await
        .unwrap();
    assert_eq!(summary.files_transferred, 3);
    assert_eq!(summary.directories_created, 3);
    assert_eq!(summary.bytes_transferred, 9 + 80_000);
    assert!(updates.len() >= 4);
    assert!(
        updates
            .windows(2)
            .all(|w| w[0].bytes_transferred <= w[1].bytes_transferred)
    );

    let dest = remote_root.join("deep").join("missing").join("target");
    assert_eq!(
        std::fs::read(dest.join("single.txt")).unwrap(),
        b"root-file"
    );
    assert_eq!(std::fs::read(dest.join("zero.txt")).unwrap(), b"");
    assert_eq!(
        std::fs::read(dest.join("pkg").join("nested").join("big.bin")).unwrap(),
        vec![0x5Au8; 80_000]
    );
    assert!(dest.join("pkg").join("empty").is_dir());

    // Uploading to an existing non-directory file returns a clear error.
    let err = client
        .upload_paths(
            &[local_root.join("single.txt")],
            "/existing_file",
            &cancel,
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(err, SftpError::Protocol(_)));

    // Uploading empty directory only succeeds and reports directories_created.
    let empty_only_summary = client
        .upload_paths(
            &[local_root.join("pkg").join("empty")],
            "/empty_dest",
            &cancel,
            |_| {},
        )
        .await
        .unwrap();
    assert_eq!(empty_only_summary.files_transferred, 0);
    assert_eq!(empty_only_summary.directories_created, 1);
    assert!(remote_root.join("empty_dest").join("empty").is_dir());

    // Cancellation returns SftpError::Cancelled immediately.
    let cancelled = TransferCancelToken::new();
    cancelled.cancel();
    let cancel_err = client
        .upload_paths(
            &[local_root.join("single.txt")],
            "/cancelled_dest",
            &cancelled,
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(cancel_err, SftpError::Cancelled));

    client.close().await.unwrap();
    drop(client);
    let _ = srv_task.await;
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn sort_dir_entries_matches_ascii_lowercase_ordering_and_prefix_filter() {
    let make_entry = |name: &str, kind: SftpFileKind| SftpDirEntry {
        name: name.to_string(),
        path: format!("/{name}"),
        longname: String::new(),
        metadata: SftpMetadata {
            kind,
            size: 0,
            permissions: 0o644,
            uid: None,
            gid: None,
            mtime: None,
            atime: None,
        },
    };

    let mut fast = vec![
        make_entry("zebra.txt", SftpFileKind::File),
        make_entry("Alpha", SftpFileKind::File),
        make_entry("alpha", SftpFileKind::File),
        make_entry("beta_dir", SftpFileKind::Directory),
        make_entry("Alpha_dir", SftpFileKind::Directory),
        make_entry("alpha_dir", SftpFileKind::Directory),
        make_entry("über.txt", SftpFileKind::File),
        make_entry("Über.txt", SftpFileKind::File),
        make_entry("README.md", SftpFileKind::File),
    ];
    let mut reference = fast.clone();

    sort_dir_entries(&mut fast);
    reference.sort_by(|a, b| {
        let a_dir = a.metadata.kind == SftpFileKind::Directory;
        let b_dir = b.metadata.kind == SftpFileKind::Directory;
        b_dir
            .cmp(&a_dir)
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
    });

    assert_eq!(fast, reference);
    assert_eq!(fast[0].name, "Alpha_dir");
    assert_eq!(fast[1].name, "alpha_dir");
    assert_eq!(fast[2].name, "beta_dir");
    assert_eq!(fast[3].name, "Alpha");
    assert_eq!(fast[4].name, "alpha");

    assert!(starts_with_ascii_case_insensitive("Cargo.toml", "cargo"));
    assert!(starts_with_ascii_case_insensitive("README.md", "read"));
    assert!(!starts_with_ascii_case_insensitive("abc", "abcd"));
    assert!(!starts_with_ascii_case_insensitive("beta", "alpha"));
}

#[test]
fn progress_throttle_enforces_byte_and_time_cadence() {
    let t0 = Instant::now();
    let mut throttle = ProgressThrottle::with_cadence(Duration::from_millis(50), 128 * 1024, 0, t0);

    // Same byte count does not emit even after interval.
    assert!(!throttle.should_emit_at(t0 + Duration::from_millis(100), 0));

    // Sub-cadence bytes within interval are throttled.
    assert!(!throttle.should_emit_at(t0 + Duration::from_millis(10), 32 * 1024));
    assert!(!throttle.should_emit_at(t0 + Duration::from_millis(20), 64 * 1024));
    assert!(!throttle.should_emit_at(t0 + Duration::from_millis(30), 96 * 1024));

    // Reaching byte cadence emits immediately even before 50ms.
    assert!(throttle.should_emit_at(t0 + Duration::from_millis(35), 128 * 1024));
    assert!(!throttle.should_emit_at(t0 + Duration::from_millis(45), 160 * 1024));

    // Crossing 50ms time cadence emits even below byte cadence.
    assert!(throttle.should_emit_at(t0 + Duration::from_millis(86), 192 * 1024));
}
