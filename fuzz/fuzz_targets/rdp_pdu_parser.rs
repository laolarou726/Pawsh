#![no_main]

use std::sync::Arc;

use ironrdp_svc::SvcProcessor as _;
use libfuzzer_sys::fuzz_target;
use pawsh_plugin_rdp::gateway::{TsguPacket, parse_http_response_head};
use pawsh_plugin_rdp::parse_rdp_uri;
use pawsh_plugin_rdp::rdpdr::{
    DeviceIoCompletion, PawshRdpdrProcessor, RdpDriveRedirectConfig, RdpdrPdu, RdpdrSharedState,
    SandboxedDriveRoot,
};
use pawsh_plugin_rdp::rdpsnd::{
    AudioFormat, NullAudioSink, PawshRdpsndProcessor, RdpAudioShared, RdpsndPdu,
};

const MAX_FUZZ_INPUT: usize = 64 * 1024;

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_FUZZ_INPUT {
        return;
    }

    // 1. MS-RDPEFS (RDPDR) PDU codec & static virtual channel processor.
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

    // 2. MS-RDPEA (RDPSND) PDU codec, AUDIO_FORMAT decoder, & virtual channel processor.
    let _ = RdpsndPdu::decode(data);
    let mut offset = 0usize;
    let _ = AudioFormat::decode(data, &mut offset);
    let mut rdpsnd = PawshRdpsndProcessor::new(Arc::new(RdpAudioShared::new(Arc::new(
        NullAudioSink::new(false),
    ))));
    let _ = rdpsnd.process(data);

    // 3. MS-TSGU (RD Gateway) packet codec & HTTP response head parser.
    let _ = TsguPacket::decode(data);
    let _ = parse_http_response_head(data);

    // 4. Text-based RDP URI and RDPDR sandbox path sanitizer.
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = parse_rdp_uri(text);
        let _ = SandboxedDriveRoot::sanitize_relative_components(text);
    }
});
