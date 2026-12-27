//! Property-based RDP PDU / RDPDR / RDPSND / RD Gateway parser tests (`proptest`)
//! and stable-Rust replay smoke tests for `fuzz/corpus/rdp_pdu_parser`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ironrdp_svc::SvcProcessor as _;
use pawsh_plugin_rdp::gateway::{TsguPacket, parse_http_response_head};
use pawsh_plugin_rdp::parse_rdp_uri;
use pawsh_plugin_rdp::rdpdr::{
    DeviceIoCompletion, PawshRdpdrProcessor, RdpDriveRedirectConfig, RdpdrPdu, RdpdrSharedState,
    SandboxedDriveRoot, ServerAnnounceRequest,
};
use pawsh_plugin_rdp::rdpsnd::{
    AudioFormat, NullAudioSink, PawshRdpsndProcessor, RdpAudioShared, RdpsndPdu,
};
use proptest::prelude::*;

fn corpus_files(target: &str) -> Vec<(PathBuf, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/corpus")
        .join(target);
    let entries = std::fs::read_dir(&dir).expect("fuzz corpus dir must exist");
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_file() {
            let bytes = std::fs::read(&path).expect("fuzz corpus seed must be readable");
            files.push((path, bytes));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    assert_ne!(
        files.len(),
        0,
        "fuzz corpus for '{target}' must contain deterministic seed files"
    );
    files
}

fn replay_rdp_seed(data: &[u8]) {
    let _ = RdpdrPdu::decode(data);
    let _ = DeviceIoCompletion::decode(data);
    let (io_tx, _io_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut rdpdr = PawshRdpdrProcessor::new(
        "pawsh-fuzz",
        &RdpDriveRedirectConfig::default(),
        Arc::new(RdpdrSharedState::default()),
        io_tx,
    );
    let _ = rdpdr.process(data);

    let _ = RdpsndPdu::decode(data);
    let mut offset = 0usize;
    let _ = AudioFormat::decode(data, &mut offset);
    let mut rdpsnd = PawshRdpsndProcessor::new(Arc::new(RdpAudioShared::new(Arc::new(
        NullAudioSink::new(false),
    ))));
    let _ = rdpsnd.process(data);

    let _ = TsguPacket::decode(data);
    let _ = parse_http_response_head(data);

    if let Ok(text) = std::str::from_utf8(data) {
        let _ = parse_rdp_uri(text);
        let _ = SandboxedDriveRoot::sanitize_relative_components(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzz_corpus_smoke_rdp_pdu_parser() {
        for (_path, bytes) in corpus_files("rdp_pdu_parser") {
            replay_rdp_seed(&bytes);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 64,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn prop_rdp_all_pdu_decoders_never_panic(
            data in proptest::collection::vec(any::<u8>(), 0..1024),
        ) {
            replay_rdp_seed(&data);
        }

        #[test]
        fn prop_rdpdr_pdu_roundtrip(
            maj in any::<u16>(),
            min in any::<u16>(),
            client_id in any::<u32>(),
            device_id in any::<u32>(),
            completion_id in any::<u32>(),
            io_status in any::<u32>(),
            payload in proptest::collection::vec(any::<u8>(), 0..128),
        ) {
            let announce = RdpdrPdu::ServerAnnounce(ServerAnnounceRequest {
                version_major: maj,
                version_minor: min,
                client_id,
            });
            prop_assert_eq!(RdpdrPdu::decode(&announce.encode()), Ok(announce));

            let comp = DeviceIoCompletion {
                device_id,
                completion_id,
                io_status,
                payload,
            };
            prop_assert_eq!(DeviceIoCompletion::decode(&comp.encode()), Ok(comp));
        }

        #[test]
        fn prop_rdpdr_path_sanitizer_blocks_parent_traversal_and_reserved_dos(
            prefix in "[a-zA-Z0-9_-]{0,12}",
            dos in prop_oneof![Just("CON"), Just("NUL"), Just("PRN"), Just("AUX"), Just("COM1"), Just("LPT1")],
        ) {
            let trav = format!("{prefix}\\..\\secret.txt");
            prop_assert!(SandboxedDriveRoot::sanitize_relative_components(&trav).is_err());

            let reserved = format!("{prefix}\\{dos}.txt");
            prop_assert!(SandboxedDriveRoot::sanitize_relative_components(&reserved).is_err());

            let drive_escape = format!("C:\\{prefix}");
            prop_assert!(SandboxedDriveRoot::sanitize_relative_components(&drive_escape).is_err());
        }

        #[test]
        fn prop_rdpsnd_pdu_roundtrip(
            ts in any::<u16>(),
            pack_size in any::<u16>(),
            left in any::<u16>(),
            right in any::<u16>(),
            block_no in any::<u8>(),
            mode in any::<u16>(),
        ) {
            let cases = [
                RdpsndPdu::Training {
                    timestamp: ts,
                    pack_size,
                },
                RdpsndPdu::SetVolume { left, right },
                RdpsndPdu::WaveConfirm {
                    timestamp: ts,
                    confirmed_block_no: block_no,
                },
                RdpsndPdu::QualityMode { mode },
                RdpsndPdu::Close,
            ];
            for pdu in cases {
                let wire = pdu.encode();
                prop_assert_eq!(RdpsndPdu::decode(&wire), Ok(pdu));
            }
        }

        #[test]
        fn prop_tsgu_packet_roundtrip(
            ver_major in any::<u8>(),
            ver_minor in any::<u8>(),
            client_version in any::<u16>(),
            extended_auth in any::<u16>(),
            status_code in any::<u32>(),
            data in proptest::collection::vec(any::<u8>(), 0..256),
        ) {
            let hs = TsguPacket::HandshakeRequest {
                ver_major,
                ver_minor,
                client_version,
                extended_auth,
            };
            prop_assert_eq!(TsguPacket::decode(&hs.encode()).ok(), Some(hs));

            let data_pkt = TsguPacket::Data(data);
            prop_assert_eq!(TsguPacket::decode(&data_pkt.encode()).ok(), Some(data_pkt));

            let ka = TsguPacket::KeepAlive;
            prop_assert_eq!(TsguPacket::decode(&ka.encode()).ok(), Some(ka));

            let close = TsguPacket::CloseChannel { status_code };
            prop_assert_eq!(TsguPacket::decode(&close.encode()).ok(), Some(close));
        }
    }
}
