use super::*;
use uuid::Uuid;

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pawsh-rdpdr-test-{label}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn exec(
    h: &mut RdpdrFsHandler,
    fid: u32,
    cid: u32,
    maj: u32,
    min: u32,
    payload: Vec<u8>,
) -> DeviceIoCompletion {
    h.handle_io_request(DeviceIoRequest {
        device_id: SHARED_DRIVE_DEVICE_ID,
        file_id: fid,
        completion_id: cid,
        major_function: maj,
        minor_function: min,
        payload,
    })
    .await
}

fn mk_create(access: u32, disp: u32, opts: u32, path: &str) -> Vec<u8> {
    let u = utf16_nul(path);
    let mut p = Vec::with_capacity(32 + u.len());
    put_u32(&mut p, access);
    put_u64s(&mut p, &[0]);
    put_u32s(&mut p, &[0, 0, disp, opts, u32::try_from(u.len()).unwrap()]);
    p.extend_from_slice(&u);
    p
}

fn mk_rw(len: u32, off: u64, data: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(32 + data.len());
    put_u32(&mut p, len);
    put_u64s(&mut p, &[off]);
    p.extend_from_slice(&[0u8; 20]);
    p.extend_from_slice(data);
    p
}

#[test]
fn path_jail_rejects_traversal_absolute_windows_escapes_nul_and_symlinks() {
    let (outside, jail) = (temp_dir("outside"), temp_dir("jail"));
    let secret = outside.join("secret.txt");
    std::fs::write(&secret, b"TOP_SECRET").unwrap();
    std::fs::write(jail.join("hello.txt"), b"inside").unwrap();
    std::fs::create_dir_all(jail.join("sub")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, jail.join("escape_link.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, jail.join("escape_dir")).unwrap();
        std::os::unix::fs::symlink(outside.join("dangling.txt"), jail.join("dangling.txt"))
            .unwrap();
    }
    let root = SandboxedDriveRoot::open(&jail, false, "Pawsh").unwrap();
    assert_eq!(
        root.resolve_existing("\\hello.txt").unwrap(),
        root.canonical_root().join("hello.txt")
    );
    assert_eq!(root.resolve_existing("\\").unwrap(), root.canonical_root());
    for bad in [
        "../outside/secret.txt",
        "..\\..\\etc\\passwd",
        "sub\\..\\..\\secret.txt",
        "C:\\Windows\\System32\\cmd.exe",
        "\\\\?\\C:\\Windows",
        "\\\\server\\share\\file.txt",
        "hello.txt:Zone.Identifier",
        "bad\0name.txt",
        "CON",
        "sub\\NUL.txt",
        "COM1",
        "LPT9.log",
    ] {
        assert!(root.resolve_existing(bad).is_err() && root.resolve_for_create(bad).is_err());
    }
    let _ = root.resolve_existing("/etc/passwd").unwrap_err();
    #[cfg(unix)]
    {
        assert_eq!(
            root.resolve_existing("\\escape_link.txt"),
            Err(RdpdrError::PathEscape)
        );
        assert_eq!(
            root.resolve_existing("\\escape_dir\\secret.txt"),
            Err(RdpdrError::PathEscape)
        );
        assert_eq!(
            root.resolve_for_create("\\escape_dir\\new.txt"),
            Err(RdpdrError::PathEscape)
        );
        assert_eq!(
            root.resolve_for_create("\\dangling.txt"),
            Err(RdpdrError::PathEscape)
        );
    }
    let _ = (
        std::fs::remove_dir_all(&jail),
        std::fs::remove_dir_all(&outside),
    );
}

#[test]
fn rdpdr_pdu_roundtrip_and_svc_handshake_sequence() {
    let ann = RdpdrPdu::ServerAnnounce(ServerAnnounceRequest {
        version_major: 1,
        version_minor: 12,
        client_id: 0x1234_5678,
    });
    let caps = RdpdrPdu::ClientCapability(default_client_capabilities());
    let comp = DeviceIoCompletion {
        device_id: SHARED_DRIVE_DEVICE_ID,
        completion_id: 99,
        io_status: STATUS_SUCCESS,
        payload: vec![1, 2, 3, 4],
    };
    assert_eq!(RdpdrPdu::decode(&ann.encode()).unwrap(), ann);
    assert_eq!(RdpdrPdu::decode(&caps.encode()).unwrap(), caps);
    assert_eq!(DeviceIoCompletion::decode(&comp.encode()).unwrap(), comp);

    let shared = Arc::new(RdpdrSharedState::new());
    let (tx, _rx) = mpsc::unbounded_channel();
    let cfg = RdpDriveRedirectConfig {
        enabled: true,
        local_path: "/tmp".to_string(),
        share_name: "Work".to_string(),
        read_only: true,
    };
    let mut proc = PawshRdpdrProcessor::new("PAWSH-HOST", &cfg, Arc::clone(&shared), tx);
    assert_eq!(proc.channel_name().as_str(), Some("rdpdr"));

    let dec = |m: &SvcMessage| RdpdrPdu::decode(&m.encode_unframed_pdu().unwrap()).unwrap();
    let s1 = proc.process(&ann.encode()).unwrap();
    assert_eq!(
        dec(&s1[0]),
        RdpdrPdu::ClientIdConfirm {
            version_major: 1,
            version_minor: 12,
            client_id: 0x1234_5678
        }
    );
    assert_eq!(
        dec(&s1[1]),
        RdpdrPdu::ClientNameRequest {
            computer_name: "PAWSH-HOST".to_string()
        }
    );

    let s2 = proc
        .process(&RdpdrPdu::ServerCapability(default_client_capabilities()).encode())
        .unwrap();
    assert!(matches!(dec(&s2[0]), RdpdrPdu::ClientCapability(_)));
    assert!(matches!(
        dec(&s2[1]),
        RdpdrPdu::DeviceListAnnounce {
            device_id: SHARED_DRIVE_DEVICE_ID,
            ..
        }
    ));

    assert!(
        proc.process(
            &RdpdrPdu::DeviceReply {
                device_id: SHARED_DRIVE_DEVICE_ID,
                result_code: STATUS_SUCCESS
            }
            .encode()
        )
        .unwrap()
        .is_empty()
    );
    assert!(shared.is_ready());
}

#[tokio::test]
async fn read_only_mode_blocks_writes_and_allows_reads_and_directory_listing() {
    let dir = temp_dir("readonly");
    std::fs::write(dir.join("notes.txt"), b"hello rdpdr").unwrap();
    let shared = Arc::new(RdpdrSharedState::new());
    let mut h = RdpdrFsHandler::new(
        SandboxedDriveRoot::open(&dir, true, "Share").unwrap(),
        Arc::clone(&shared),
    );

    let open = exec(
        &mut h,
        0,
        1,
        IRP_MJ_CREATE,
        0,
        mk_create(1, FILE_OPEN, 0x0040, "\\notes.txt"),
    )
    .await;
    let fid = u32_le(&open.payload, 0).unwrap();
    let rd = exec(&mut h, fid, 2, IRP_MJ_READ, 0, mk_rw(64, 0, &[])).await;
    assert_eq!(
        (
            open.io_status,
            rd.io_status,
            &rd.payload[4..15],
            shared.bytes_read()
        ),
        (
            STATUS_SUCCESS,
            STATUS_SUCCESS,
            b"hello rdpdr".as_slice(),
            11
        )
    );

    assert_eq!(
        exec(&mut h, fid, 3, IRP_MJ_WRITE, 0, mk_rw(4, 0, b"evil"))
            .await
            .io_status,
        STATUS_ACCESS_DENIED
    );
    assert_eq!(
        exec(
            &mut h,
            0,
            4,
            IRP_MJ_CREATE,
            0,
            mk_create(0x4000_0000, FILE_CREATE, 0x0040, "\\blocked.txt")
        )
        .await
        .io_status,
        STATUS_ACCESS_DENIED
    );
    assert_eq!(
        std::fs::read(dir.join("notes.txt")).unwrap(),
        b"hello rdpdr"
    );

    assert_eq!(
        exec(
            &mut h,
            fid,
            5,
            IRP_MJ_QUERY_INFORMATION,
            0,
            FILE_STANDARD_INFORMATION.to_le_bytes().to_vec()
        )
        .await
        .io_status,
        STATUS_SUCCESS
    );
    assert_eq!(
        exec(
            &mut h,
            fid,
            6,
            IRP_MJ_QUERY_VOLUME_INFORMATION,
            0,
            FILE_FS_VOLUME_INFORMATION.to_le_bytes().to_vec()
        )
        .await
        .io_status,
        STATUS_SUCCESS
    );
    assert_eq!(
        exec(&mut h, fid, 7, IRP_MJ_CLOSE, 0, Vec::new())
            .await
            .io_status,
        STATUS_SUCCESS
    );
    assert_eq!(shared.open_handles(), 0);

    let did = u32_le(
        &exec(
            &mut h,
            0,
            8,
            IRP_MJ_CREATE,
            0,
            mk_create(1, FILE_OPEN, 0x0001, "\\"),
        )
        .await
        .payload,
        0,
    )
    .unwrap();
    let pat = utf16_nul("\\*");
    let mut dp = Vec::with_capacity(32 + pat.len());
    put_u32(&mut dp, FILE_NAMES_INFORMATION);
    dp.push(1);
    put_u32(&mut dp, u32::try_from(pat.len()).unwrap());
    dp.extend_from_slice(&[0u8; 23]);
    dp.extend_from_slice(&pat);
    let e1 = exec(
        &mut h,
        did,
        9,
        IRP_MJ_DIRECTORY_CONTROL,
        IRP_MN_QUERY_DIRECTORY,
        dp.clone(),
    )
    .await;
    assert_eq!(
        (e1.io_status, utf16_dec(&e1.payload[16..]).as_str()),
        (STATUS_SUCCESS, "notes.txt")
    );
    dp[4] = 0;
    assert_eq!(
        exec(
            &mut h,
            did,
            10,
            IRP_MJ_DIRECTORY_CONTROL,
            IRP_MN_QUERY_DIRECTORY,
            dp
        )
        .await
        .io_status,
        STATUS_NO_MORE_FILES
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn read_write_mode_creates_writes_and_reads_within_sandbox() {
    let dir = temp_dir("readwrite");
    let shared = Arc::new(RdpdrSharedState::new());
    let mut h = RdpdrFsHandler::new(
        SandboxedDriveRoot::open(&dir, false, "RWShare").unwrap(),
        Arc::clone(&shared),
    );
    let cr = exec(
        &mut h,
        0,
        1,
        IRP_MJ_CREATE,
        0,
        mk_create(0x4000_0000, FILE_CREATE, 0x0040, "\\created.bin"),
    )
    .await;
    assert_eq!(cr.io_status, STATUS_SUCCESS);
    let fid = u32_le(&cr.payload, 0).unwrap();
    assert_eq!(
        exec(&mut h, fid, 2, IRP_MJ_WRITE, 0, mk_rw(5, 0, b"pawsh"))
            .await
            .io_status,
        STATUS_SUCCESS
    );
    assert_eq!(
        (
            shared.bytes_written(),
            std::fs::read(dir.join("created.bin")).unwrap()
        ),
        (5, b"pawsh".to_vec())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_client_capabilities_iocode1_advertises_only_implemented_irps() {
    let caps = default_client_capabilities();
    let general = caps
        .iter()
        .find(|c| c.capability_type == 1)
        .expect("general capability set");
    assert_eq!(general.version, 2);
    assert_eq!(general.data.len(), 36);
    let io_code1 = u32_le(&general.data, 12).expect("ioCode1 field");
    assert_eq!(io_code1, SUPPORTED_RDPDR_IOCODE1);
    assert_eq!(io_code1, 0x0000_151D);

    for implemented in [
        RDPDR_IRP_MJ_CREATE_CAP,
        RDPDR_IRP_MJ_CLOSE_CAP,
        RDPDR_IRP_MJ_READ_CAP,
        RDPDR_IRP_MJ_WRITE_CAP,
        RDPDR_IRP_MJ_QUERY_VOLUME_INFORMATION_CAP,
        RDPDR_IRP_MJ_QUERY_INFORMATION_CAP,
        RDPDR_IRP_MJ_DIRECTORY_CONTROL_CAP,
    ] {
        assert_ne!(
            io_code1 & implemented,
            0,
            "expected implemented cap bit 0x{implemented:04x} to be set"
        );
    }
    for unimplemented in [
        RDPDR_IRP_MJ_CLEANUP_CAP,
        RDPDR_IRP_MJ_FLUSH_BUFFERS_CAP,
        RDPDR_IRP_MJ_SHUTDOWN_CAP,
        RDPDR_IRP_MJ_DEVICE_CONTROL_CAP,
        RDPDR_IRP_MJ_SET_VOLUME_INFORMATION_CAP,
        RDPDR_IRP_MJ_SET_INFORMATION_CAP,
        RDPDR_IRP_MJ_LOCK_CONTROL_CAP,
    ] {
        assert_eq!(
            io_code1 & unimplemented,
            0,
            "unimplemented cap bit 0x{unimplemented:04x} must NOT be advertised"
        );
    }
}

#[test]
fn file_both_directory_information_places_filename_at_exact_offset_94() {
    let dir = temp_dir("wire-offsets");
    let path = dir.join("hello.txt");
    std::fs::write(&path, b"payload").unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    let expected_utf16 = utf16_raw("hello.txt");

    // MS-FSCC §2.4.8 FILE_BOTH_DIRECTORY_INFORMATION:
    // offset 60..64: FileNameLength, 64..68: EaSize, 68: ShortNameLength,
    // 69: Reserved, 70..94: ShortName[24], 94..: FileName (UTF-16LE).
    let both = encode_dir_entry(FILE_BOTH_DIRECTORY_INFORMATION, "hello.txt", &meta, false)
        .expect("encode FILE_BOTH_DIRECTORY_INFORMATION");
    assert_eq!(
        u32_le(&both, 60).unwrap(),
        u32::try_from(expected_utf16.len()).unwrap()
    );
    assert_eq!(both[68], 0, "ShortNameLength at offset 68");
    assert_eq!(both[69], 0, "Reserved pad byte at offset 69");
    assert_eq!(&both[70..94], &[0u8; 24], "ShortName at offsets 70..94");
    assert_eq!(
        &both[94..],
        expected_utf16.as_slice(),
        "FileName must start at exact even byte offset 94"
    );
    assert_eq!(both.len(), 94 + expected_utf16.len());

    // Sanity-check sibling directory info classes too.
    let basic = encode_dir_entry(FILE_DIRECTORY_INFORMATION, "hello.txt", &meta, false).unwrap();
    assert_eq!(&basic[64..], expected_utf16.as_slice());
    let full =
        encode_dir_entry(FILE_FULL_DIRECTORY_INFORMATION, "hello.txt", &meta, false).unwrap();
    assert_eq!(&full[68..], expected_utf16.as_slice());
    let names = encode_dir_entry(FILE_NAMES_INFORMATION, "hello.txt", &meta, false).unwrap();
    assert_eq!(&names[12..], expected_utf16.as_slice());

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn toctou_symlink_swap_after_create_cannot_read_write_query_or_delete_outside_file() {
    let (outside, jail) = (temp_dir("toctou-outside"), temp_dir("toctou-jail"));
    let secret = outside.join("secret.txt");
    std::fs::write(&secret, b"TOP_SECRET_OUTSIDE_DATA").unwrap();
    let target = jail.join("target.txt");
    std::fs::write(&target, b"INSIDE_OK").unwrap();
    let sub = jail.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("inner.txt"), b"inner").unwrap();

    let shared = Arc::new(RdpdrSharedState::new());
    let mut h = RdpdrFsHandler::new(
        SandboxedDriveRoot::open(&jail, false, "Sandbox").unwrap(),
        Arc::clone(&shared),
    );

    // 1. Open regular file inside sandbox with read+write and FILE_DELETE_ON_CLOSE (0x1000).
    let open = exec(
        &mut h,
        0,
        1,
        IRP_MJ_CREATE,
        0,
        mk_create(0xC000_0000, FILE_OPEN, 0x0040 | 0x1000, "\\target.txt"),
    )
    .await;
    assert_eq!(open.io_status, STATUS_SUCCESS);
    let fid = u32_le(&open.payload, 0).unwrap();

    // 2. Open subdirectory inside sandbox.
    let open_dir = exec(
        &mut h,
        0,
        2,
        IRP_MJ_CREATE,
        0,
        mk_create(1, FILE_OPEN, 0x0001, "\\sub"),
    )
    .await;
    assert_eq!(open_dir.io_status, STATUS_SUCCESS);
    let did = u32_le(&open_dir.payload, 0).unwrap();

    // 3. Attacker swaps both paths inside jail to symlinks pointing outside AFTER IRP_MJ_CREATE!
    std::fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(&secret, &target).unwrap();
    std::fs::remove_dir_all(&sub).unwrap();
    std::os::unix::fs::symlink(&outside, &sub).unwrap();

    // 4. READ on held fd still reads original in-jail inode, NEVER the outside secret.
    let rd = exec(&mut h, fid, 3, IRP_MJ_READ, 0, mk_rw(64, 0, &[])).await;
    assert_eq!(rd.io_status, STATUS_SUCCESS);
    let rd_len = usize::try_from(u32_le(&rd.payload, 0).unwrap()).unwrap();
    assert_eq!(&rd.payload[4..4 + rd_len], b"INSIDE_OK");

    // 5. QUERY_INFORMATION uses held fd metadata (size 9, NOT outside file's size 23).
    let qi = exec(
        &mut h,
        fid,
        4,
        IRP_MJ_QUERY_INFORMATION,
        0,
        FILE_STANDARD_INFORMATION.to_le_bytes().to_vec(),
    )
    .await;
    assert_eq!(qi.io_status, STATUS_SUCCESS);
    // payload[0..4] is u32 len; FILE_STANDARD_INFORMATION has AllocationSize(8) then EndOfFile(8).
    let end_of_file = u64_le(&qi.payload, 4 + 8).unwrap();
    assert_eq!(end_of_file, 9);

    // 6. WRITE on held fd writes to unlinked original inode, NEVER mutating outside/secret.txt.
    let wr = exec(&mut h, fid, 5, IRP_MJ_WRITE, 0, mk_rw(9, 0, b"MUTATED!!")).await;
    assert_eq!(wr.io_status, STATUS_SUCCESS);
    assert_eq!(
        std::fs::read(&secret).unwrap(),
        b"TOP_SECRET_OUTSIDE_DATA",
        "outside file must never be written via swapped symlink"
    );

    // 7. CLOSE with delete_on_close re-validates via resolve_existing_for_delete and rejects the
    //    symlink with STATUS_ACCESS_DENIED; outside/secret.txt remains intact.
    let cl = exec(&mut h, fid, 6, IRP_MJ_CLOSE, 0, Vec::new()).await;
    assert_eq!(cl.io_status, STATUS_ACCESS_DENIED);
    assert!(secret.exists(), "outside file must not be deleted");
    assert_eq!(std::fs::read(&secret).unwrap(), b"TOP_SECRET_OUTSIDE_DATA");

    // 8. Truncate/overwrite on the swapped symlink is also rejected with STATUS_ACCESS_DENIED.
    let ow = exec(
        &mut h,
        0,
        7,
        IRP_MJ_CREATE,
        0,
        mk_create(0x4000_0000, FILE_OVERWRITE, 0x0040, "\\target.txt"),
    )
    .await;
    assert_eq!(ow.io_status, STATUS_ACCESS_DENIED);
    assert_eq!(std::fs::read(&secret).unwrap(), b"TOP_SECRET_OUTSIDE_DATA");

    // 9. Directory listing and query_info on swapped subdirectory reject with STATUS_ACCESS_DENIED.
    let pat = utf16_nul("\\*");
    let mut dp = Vec::with_capacity(32 + pat.len());
    put_u32(&mut dp, FILE_BOTH_DIRECTORY_INFORMATION);
    dp.push(1);
    put_u32(&mut dp, u32::try_from(pat.len()).unwrap());
    dp.extend_from_slice(&[0u8; 23]);
    dp.extend_from_slice(&pat);
    assert_eq!(
        exec(
            &mut h,
            did,
            8,
            IRP_MJ_DIRECTORY_CONTROL,
            IRP_MN_QUERY_DIRECTORY,
            dp
        )
        .await
        .io_status,
        STATUS_ACCESS_DENIED
    );
    assert_eq!(
        exec(
            &mut h,
            did,
            9,
            IRP_MJ_QUERY_INFORMATION,
            0,
            FILE_BASIC_INFORMATION.to_le_bytes().to_vec()
        )
        .await
        .io_status,
        STATUS_ACCESS_DENIED
    );

    let _ = (
        std::fs::remove_dir_all(&jail),
        std::fs::remove_dir_all(&outside),
    );
}

#[tokio::test]
async fn delete_on_close_surfaces_errors_and_dir_control_skips_vanished_entries() {
    let dir = temp_dir("delete-and-dirskip");
    std::fs::write(dir.join("a_vanish.txt"), b"gone").unwrap();
    std::fs::write(dir.join("b_keep.txt"), b"stay").unwrap();
    let nonempty = dir.join("nonempty");
    std::fs::create_dir_all(&nonempty).unwrap();
    std::fs::write(nonempty.join("child.txt"), b"x").unwrap();

    let shared = Arc::new(RdpdrSharedState::new());
    let mut h = RdpdrFsHandler::new(
        SandboxedDriveRoot::open(&dir, false, "RW").unwrap(),
        Arc::clone(&shared),
    );

    // 1. delete_on_close on a non-empty directory surfaces STATUS_UNSUCCESSFUL (not swallowed).
    let open_ne = exec(
        &mut h,
        0,
        1,
        IRP_MJ_CREATE,
        0,
        mk_create(0x0001_0000, FILE_OPEN, 0x0001 | 0x1000, "\\nonempty"),
    )
    .await;
    assert_eq!(open_ne.io_status, STATUS_SUCCESS);
    let ne_fid = u32_le(&open_ne.payload, 0).unwrap();
    assert_eq!(
        exec(&mut h, ne_fid, 2, IRP_MJ_CLOSE, 0, Vec::new())
            .await
            .io_status,
        STATUS_UNSUCCESSFUL
    );
    assert!(nonempty.exists());

    // 2. delete_on_close on a regular in-jail file succeeds and deletes the file.
    let tmp = dir.join("temp_del.txt");
    std::fs::write(&tmp, b"bye").unwrap();
    let open_tmp = exec(
        &mut h,
        0,
        3,
        IRP_MJ_CREATE,
        0,
        mk_create(0x4000_0000, FILE_OPEN, 0x0040 | 0x1000, "\\temp_del.txt"),
    )
    .await;
    let tmp_fid = u32_le(&open_tmp.payload, 0).unwrap();
    assert_eq!(
        exec(&mut h, tmp_fid, 4, IRP_MJ_CLOSE, 0, Vec::new())
            .await
            .io_status,
        STATUS_SUCCESS
    );
    assert!(!tmp.exists());

    // 3. Directory listing skips vanished entries and advances cursor to subsequent entries.
    let open_root = exec(
        &mut h,
        0,
        5,
        IRP_MJ_CREATE,
        0,
        mk_create(1, FILE_OPEN, 0x0001, "\\"),
    )
    .await;
    let root_did = u32_le(&open_root.payload, 0).unwrap();
    let pat = utf16_nul("\\*.txt");
    let mut dp = Vec::with_capacity(32 + pat.len());
    put_u32(&mut dp, FILE_NAMES_INFORMATION);
    dp.push(1);
    put_u32(&mut dp, u32::try_from(pat.len()).unwrap());
    dp.extend_from_slice(&[0u8; 23]);
    dp.extend_from_slice(&pat);

    // First query scans both `a_vanish.txt` and `b_keep.txt`, returning `a_vanish.txt`.
    let first = exec(
        &mut h,
        root_did,
        6,
        IRP_MJ_DIRECTORY_CONTROL,
        IRP_MN_QUERY_DIRECTORY,
        dp.clone(),
    )
    .await;
    assert_eq!(first.io_status, STATUS_SUCCESS);
    assert_eq!(utf16_dec(&first.payload[16..]), "a_vanish.txt");

    // Re-open and remove `a_vanish.txt` BEFORE advancing past a cached entry:
    // create `c_after.txt`, re-scan, then delete `b_keep.txt` so cursor skips `b_keep.txt`
    // and still yields `c_after.txt`!
    std::fs::write(dir.join("c_after.txt"), b"last").unwrap();
    let rescan = exec(
        &mut h,
        root_did,
        7,
        IRP_MJ_DIRECTORY_CONTROL,
        IRP_MN_QUERY_DIRECTORY,
        dp.clone(),
    )
    .await;
    assert_eq!(rescan.io_status, STATUS_SUCCESS);
    assert_eq!(utf16_dec(&rescan.payload[16..]), "a_vanish.txt");

    // Delete `b_keep.txt` after the scan populated `dir_entries`!
    std::fs::remove_file(dir.join("b_keep.txt")).unwrap();
    dp[4] = 0; // continuation query
    let next = exec(
        &mut h,
        root_did,
        8,
        IRP_MJ_DIRECTORY_CONTROL,
        IRP_MN_QUERY_DIRECTORY,
        dp,
    )
    .await;
    assert_eq!(next.io_status, STATUS_SUCCESS);
    assert_eq!(
        utf16_dec(&next.payload[16..]),
        "c_after.txt",
        "vanished b_keep.txt must be skipped instead of aborting the listing"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
