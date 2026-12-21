//! Pure-Rust RFC 854 Telnet IAC protocol state machine supporting:
//! - Split-packet IAC / `WILL` / `WONT` / `DO` / `DONT` / `SB ... SE` framing
//! - `IAC IAC` (`0xFF 0xFF`) unescaping on receive and escaping on transmit
//! - **NAWS (RFC 1073, option 31)** dynamic window size subnegotiation (with `0xFF` doubling!)
//! - **TTYPE (RFC 1091, option 24)** terminal-type reply (`xterm-256color`, configurable)
//! - **SGA (option 3)**, **ECHO (option 1)**, and **BINARY (option 0)** loop-free negotiation
//! - Keepalive `IAC NOP`, `IAC BRK`, and `IAC AYT` command builders

/// Interpret As Command escape byte (`255`).
pub const IAC: u8 = 255;
/// Refusal to accept remote option (`254`).
pub const DONT: u8 = 254;
/// Request for remote option (`253`).
pub const DO: u8 = 253;
/// Refusal to enable local option (`252`).
pub const WONT: u8 = 252;
/// Offer / confirmation to enable local option (`251`).
pub const WILL: u8 = 251;
/// Subnegotiation begin (`250`).
pub const SB: u8 = 250;
/// Go Ahead (`249`).
pub const GA: u8 = 249;
/// Erase Line (`248`).
pub const EL: u8 = 248;
/// Erase Character (`247`).
pub const EC: u8 = 247;
/// Are You There (`246`).
pub const AYT: u8 = 246;
/// Abort Output (`245`).
pub const AO: u8 = 245;
/// Interrupt Process (`244`).
pub const IP: u8 = 244;
/// Break (`243`).
pub const BRK: u8 = 243;
/// Data Mark (`242`).
pub const DM: u8 = 242;
/// No Operation (`241`).
pub const NOP: u8 = 241;
/// Subnegotiation end (`240`).
pub const SE: u8 = 240;

/// RFC 856 Binary Transmission option (`0`).
pub const OPT_BINARY: u8 = 0;
/// RFC 857 Echo option (`1`).
pub const OPT_ECHO: u8 = 1;
/// RFC 858 Suppress Go Ahead option (`3`).
pub const OPT_SGA: u8 = 3;
/// RFC 1091 Terminal Type option (`24`).
pub const OPT_TTYPE: u8 = 24;
/// RFC 1073 Negotiate About Window Size option (`31`).
pub const OPT_NAWS: u8 = 31;

/// RFC 1091 TTYPE `IS` sub-command (`0`).
pub const TTYPE_IS: u8 = 0;
/// RFC 1091 TTYPE `SEND` sub-command (`1`).
pub const TTYPE_SEND: u8 = 1;

/// Maximum buffered subnegotiation payload length (protects against malformed/DoS peers).
const MAX_SUBNEG_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseState {
    Data,
    Iac,
    Negotiate(u8),
    SubnegOption,
    SubnegData(u8),
    SubnegIac(u8),
}

/// Snapshot of negotiated RFC 854 options exposed to session UI badges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TelnetNegotiationState {
    pub local_binary: bool,
    pub remote_binary: bool,
    pub remote_echo: bool,
    pub local_sga: bool,
    pub remote_sga: bool,
    pub naws_enabled: bool,
    pub ttype_enabled: bool,
}

/// Output produced by feeding an incoming byte slice into [`TelnetIacMachine::process_incoming`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IacProcessOutput {
    /// Clean terminal payload bytes with all IAC frames stripped and `IAC IAC` unescaped.
    pub app_data: Vec<u8>,
    /// Protocol negotiation/subnegotiation responses to transmit back to the peer.
    pub responses: Vec<u8>,
    /// `true` when any negotiated option flag changed (e.g. `remote_echo`, `naws`, `sga`).
    pub state_changed: bool,
}

/// Stateful RFC 854 Telnet IAC parser & option negotiator.
#[derive(Clone, Debug)]
pub struct TelnetIacMachine {
    state: ParseState,
    subneg_buf: Vec<u8>,
    term_type: String,
    cols: u16,
    rows: u16,
    negotiated: TelnetNegotiationState,
    // Track proactive offers to prevent duplicate `WILL`/`DO` replies (RFC 1143 loop avoidance).
    will_sent_naws: bool,
    will_sent_ttype: bool,
    will_sent_sga: bool,
    do_sent_sga: bool,
}

impl TelnetIacMachine {
    pub fn new(term_type: impl Into<String>, cols: u16, rows: u16) -> Self {
        let mut tt = term_type.into();
        if tt.trim().is_empty() {
            tt = "xterm-256color".to_string();
        }
        Self {
            state: ParseState::Data,
            subneg_buf: Vec::new(),
            term_type: tt,
            cols: cols.max(1),
            rows: rows.max(1),
            negotiated: TelnetNegotiationState::default(),
            will_sent_naws: false,
            will_sent_ttype: false,
            will_sent_sga: false,
            do_sent_sga: false,
        }
    }

    pub const fn negotiated(&self) -> TelnetNegotiationState {
        self.negotiated
    }

    pub const fn remote_echo(&self) -> bool {
        self.negotiated.remote_echo
    }

    pub const fn naws_enabled(&self) -> bool {
        self.negotiated.naws_enabled
    }

    /// Generates initial proactive Telnet client advertisements (`WILL NAWS`, `WILL TTYPE`,
    /// `WILL SGA`, `DO SGA`) sent right after TCP connect so network devices negotiate quickly.
    pub fn initial_handshake(&mut self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12);
        if !self.will_sent_naws {
            self.will_sent_naws = true;
            out.extend_from_slice(&[IAC, WILL, OPT_NAWS]);
        }
        if !self.will_sent_ttype {
            self.will_sent_ttype = true;
            out.extend_from_slice(&[IAC, WILL, OPT_TTYPE]);
        }
        if !self.will_sent_sga {
            self.will_sent_sga = true;
            out.extend_from_slice(&[IAC, WILL, OPT_SGA]);
        }
        if !self.do_sent_sga {
            self.do_sent_sga = true;
            out.extend_from_slice(&[IAC, DO, OPT_SGA]);
        }
        out
    }

    /// Updates cached terminal dimensions and returns an RFC 1073 NAWS subnegotiation packet
    /// if NAWS has been agreed upon by the server.
    pub fn update_window_size(&mut self, cols: u16, rows: u16) -> Option<Vec<u8>> {
        self.cols = cols.max(1);
        self.rows = rows.max(1);
        if self.negotiated.naws_enabled {
            Some(encode_naws(self.cols, self.rows))
        } else {
            None
        }
    }

    /// Processes an arbitrary chunk of raw bytes received from the Telnet TCP socket,
    /// handling split-packet IAC/SB frames seamlessly across calls.
    pub fn process_incoming(&mut self, input: &[u8]) -> IacProcessOutput {
        let mut out = IacProcessOutput {
            app_data: Vec::with_capacity(input.len()),
            responses: Vec::new(),
            state_changed: false,
        };
        let prev = self.negotiated;

        for &byte in input {
            match self.state {
                ParseState::Data => {
                    if byte == IAC {
                        self.state = ParseState::Iac;
                    } else {
                        out.app_data.push(byte);
                    }
                }
                ParseState::Iac => match byte {
                    IAC => {
                        out.app_data.push(IAC);
                        self.state = ParseState::Data;
                    }
                    WILL | WONT | DO | DONT => {
                        self.state = ParseState::Negotiate(byte);
                    }
                    SB => {
                        self.subneg_buf.clear();
                        self.state = ParseState::SubnegOption;
                    }
                    AYT => {
                        out.responses.extend_from_slice(&[IAC, NOP]);
                        self.state = ParseState::Data;
                    }
                    // Two-byte commands without arguments (`SE`, `NOP`, `DM`, `BRK`, `IP`, `AO`, `EC`, `EL`, `GA`)
                    _ => {
                        self.state = ParseState::Data;
                    }
                },
                ParseState::Negotiate(cmd) => {
                    self.handle_negotiation(cmd, byte, &mut out.responses);
                    self.state = ParseState::Data;
                }
                ParseState::SubnegOption => {
                    self.subneg_buf.clear();
                    self.state = ParseState::SubnegData(byte);
                }
                ParseState::SubnegData(opt) => {
                    if byte == IAC {
                        self.state = ParseState::SubnegIac(opt);
                    } else if self.subneg_buf.len() < MAX_SUBNEG_BYTES {
                        self.subneg_buf.push(byte);
                    }
                }
                ParseState::SubnegIac(opt) => match byte {
                    IAC => {
                        if self.subneg_buf.len() < MAX_SUBNEG_BYTES {
                            self.subneg_buf.push(IAC);
                        }
                        self.state = ParseState::SubnegData(opt);
                    }
                    SE => {
                        self.handle_subnegotiation(opt, &mut out.responses);
                        self.subneg_buf.clear();
                        self.state = ParseState::Data;
                    }
                    // Malformed stream recovery: treat as fresh IAC command.
                    WILL | WONT | DO | DONT => {
                        self.subneg_buf.clear();
                        self.state = ParseState::Negotiate(byte);
                    }
                    _ => {
                        self.subneg_buf.clear();
                        self.state = ParseState::Data;
                    }
                },
            }
        }

        out.state_changed = self.negotiated != prev;
        out
    }

    fn handle_negotiation(&mut self, cmd: u8, opt: u8, responses: &mut Vec<u8>) {
        match (cmd, opt) {
            // Server requests WE enable an option (`DO <opt>`)
            (DO, OPT_NAWS) => {
                if !self.negotiated.naws_enabled {
                    self.negotiated.naws_enabled = true;
                    if !self.will_sent_naws {
                        self.will_sent_naws = true;
                        responses.extend_from_slice(&[IAC, WILL, OPT_NAWS]);
                    }
                    responses.extend_from_slice(&encode_naws(self.cols, self.rows));
                }
            }
            (DO, OPT_TTYPE) => {
                if !self.negotiated.ttype_enabled {
                    self.negotiated.ttype_enabled = true;
                    if !self.will_sent_ttype {
                        self.will_sent_ttype = true;
                        responses.extend_from_slice(&[IAC, WILL, OPT_TTYPE]);
                    }
                }
            }
            (DO, OPT_SGA) => {
                if !self.negotiated.local_sga {
                    self.negotiated.local_sga = true;
                    if !self.will_sent_sga {
                        self.will_sent_sga = true;
                        responses.extend_from_slice(&[IAC, WILL, OPT_SGA]);
                    }
                }
            }
            (DO, OPT_BINARY) => {
                if !self.negotiated.local_binary {
                    self.negotiated.local_binary = true;
                    responses.extend_from_slice(&[IAC, WILL, OPT_BINARY]);
                }
            }
            (DO, other) => {
                // Refuse unsupported options (including `DO ECHO`, since client shouldn't echo remote data).
                responses.extend_from_slice(&[IAC, WONT, other]);
            }

            // Server requests WE disable an option (`DONT <opt>`)
            (DONT, OPT_NAWS) => {
                if self.negotiated.naws_enabled {
                    self.negotiated.naws_enabled = false;
                    self.will_sent_naws = false;
                    responses.extend_from_slice(&[IAC, WONT, OPT_NAWS]);
                }
            }
            (DONT, OPT_TTYPE) => {
                if self.negotiated.ttype_enabled {
                    self.negotiated.ttype_enabled = false;
                    self.will_sent_ttype = false;
                    responses.extend_from_slice(&[IAC, WONT, OPT_TTYPE]);
                }
            }
            (DONT, OPT_SGA) => {
                if self.negotiated.local_sga {
                    self.negotiated.local_sga = false;
                    self.will_sent_sga = false;
                    responses.extend_from_slice(&[IAC, WONT, OPT_SGA]);
                }
            }
            (DONT, OPT_BINARY) => {
                if self.negotiated.local_binary {
                    self.negotiated.local_binary = false;
                    responses.extend_from_slice(&[IAC, WONT, OPT_BINARY]);
                }
            }
            // Server offers to enable an option (`WILL <opt>`)
            (WILL, OPT_ECHO) => {
                if !self.negotiated.remote_echo {
                    self.negotiated.remote_echo = true;
                    responses.extend_from_slice(&[IAC, DO, OPT_ECHO]);
                }
            }
            (WILL, OPT_SGA) => {
                if !self.negotiated.remote_sga {
                    self.negotiated.remote_sga = true;
                    if !self.do_sent_sga {
                        self.do_sent_sga = true;
                        responses.extend_from_slice(&[IAC, DO, OPT_SGA]);
                    }
                }
            }
            (WILL, OPT_BINARY) => {
                if !self.negotiated.remote_binary {
                    self.negotiated.remote_binary = true;
                    responses.extend_from_slice(&[IAC, DO, OPT_BINARY]);
                }
            }
            (WILL, other) => {
                responses.extend_from_slice(&[IAC, DONT, other]);
            }

            // Server stops an option (`WONT <opt>`)
            (WONT, OPT_ECHO) => {
                if self.negotiated.remote_echo {
                    self.negotiated.remote_echo = false;
                    responses.extend_from_slice(&[IAC, DONT, OPT_ECHO]);
                }
            }
            (WONT, OPT_SGA) => {
                if self.negotiated.remote_sga {
                    self.negotiated.remote_sga = false;
                    self.do_sent_sga = false;
                    responses.extend_from_slice(&[IAC, DONT, OPT_SGA]);
                }
            }
            (WONT, OPT_BINARY) if self.negotiated.remote_binary => {
                self.negotiated.remote_binary = false;
                responses.extend_from_slice(&[IAC, DONT, OPT_BINARY]);
            }
            // Already disabled `DONT`/`WONT` or unknown command: stay silent to avoid negotiation loops.
            _ => {}
        }
    }

    fn handle_subnegotiation(&self, opt: u8, responses: &mut Vec<u8>) {
        if opt == OPT_TTYPE && self.subneg_buf.first() == Some(&TTYPE_SEND) {
            responses.extend_from_slice(&encode_ttype_is(&self.term_type));
        }
    }
}

/// Encodes an RFC 1073 NAWS window-size subnegotiation packet:
/// `IAC SB NAWS <w_hi> <w_lo> <h_hi> <h_lo> IAC SE`, doubling any `0xFF` byte per RFC 1073.
pub fn encode_naws(cols: u16, rows: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(13);
    out.extend_from_slice(&[IAC, SB, OPT_NAWS]);
    for b in [
        (cols >> 8) as u8,
        (cols & 0xFF) as u8,
        (rows >> 8) as u8,
        (rows & 0xFF) as u8,
    ] {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
    out.extend_from_slice(&[IAC, SE]);
    out
}

/// Encodes an RFC 1091 TTYPE `IS` subnegotiation reply:
/// `IAC SB TTYPE TTYPE_IS <term_type> IAC SE`, doubling any `0xFF` bytes.
pub fn encode_ttype_is(term_type: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(term_type.len() + 6);
    out.extend_from_slice(&[IAC, SB, OPT_TTYPE, TTYPE_IS]);
    for &b in term_type.as_bytes() {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
    out.extend_from_slice(&[IAC, SE]);
    out
}

/// Escapes outgoing user data bytes for RFC 854 Telnet streams by doubling literal `0xFF` bytes.
pub fn escape_telnet_data(data: &[u8]) -> Vec<u8> {
    if !data.contains(&IAC) {
        return data.to_vec();
    }
    let mut out = Vec::with_capacity(data.len() + 4);
    for &b in data {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
    out
}

/// Returns the 2-byte RFC 854 `IAC NOP` keepalive packet.
pub const fn iac_nop() -> [u8; 2] {
    [IAC, NOP]
}

/// Returns the 2-byte RFC 854 `IAC BRK` break command packet.
pub const fn iac_break() -> [u8; 2] {
    [IAC, BRK]
}

/// Returns the 2-byte RFC 854 `IAC AYT` ("Are You There?") probe packet.
pub const fn iac_ayt() -> [u8; 2] {
    [IAC, AYT]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn naws_encoding_handles_standard_and_255_byte_escaping() {
        assert_eq!(
            encode_naws(80, 24),
            vec![IAC, SB, OPT_NAWS, 0x00, 80, 0x00, 24, IAC, SE]
        );
        // 255 = 0x00FF -> low byte 0xFF MUST be doubled to 0xFF 0xFF!
        assert_eq!(
            encode_naws(255, 511),
            vec![
                IAC, SB, OPT_NAWS, 0x00, 0xFF, 0xFF, 0x01, 0xFF, 0xFF, IAC, SE
            ]
        );
    }

    #[test]
    fn ttype_subnegotiation_replies_with_configured_terminal_type() {
        let mut iac = TelnetIacMachine::new("xterm-256color", 120, 40);
        // Server sends DO TTYPE
        let r1 = iac.process_incoming(&[IAC, DO, OPT_TTYPE]);
        assert_eq!(r1.app_data, [] as [u8; 0]);
        assert_eq!(r1.responses, vec![IAC, WILL, OPT_TTYPE]);
        assert!(iac.negotiated().ttype_enabled);

        // Server sends SB TTYPE SEND SE split across 1-byte packets
        let frame = [IAC, SB, OPT_TTYPE, TTYPE_SEND, IAC, SE];
        let mut collected_resp = Vec::new();
        for &b in &frame {
            let res = iac.process_incoming(&[b]);
            assert_eq!(res.app_data, [] as [u8; 0]);
            collected_resp.extend_from_slice(&res.responses);
        }
        assert_eq!(collected_resp, encode_ttype_is("xterm-256color"));
    }

    #[test]
    fn split_packet_iac_and_unescaping_preserve_exact_app_data() {
        let mut iac = TelnetIacMachine::new("xterm-256color", 100, 30);
        // Split across arbitrary chunk boundaries: "Hi" + IAC IAC (0xFF) + IAC DO NAWS + "!"
        let chunks: &[&[u8]] = &[b"Hi", &[IAC], &[IAC, IAC], &[DO], &[OPT_NAWS, b'!']];
        let mut app = Vec::new();
        let mut resp = Vec::new();
        for chunk in chunks {
            let out = iac.process_incoming(chunk);
            app.extend_from_slice(&out.app_data);
            resp.extend_from_slice(&out.responses);
        }
        assert_eq!(app, vec![b'H', b'i', 0xFF, b'!']);

        let mut expected_resp = vec![IAC, WILL, OPT_NAWS];
        expected_resp.extend_from_slice(&encode_naws(100, 30));
        assert_eq!(resp, expected_resp);

        // Subsequent resize emits NAWS update immediately
        assert_eq!(iac.update_window_size(132, 50), Some(encode_naws(132, 50)));
    }

    #[test]
    fn echo_sga_binary_and_refused_options_negotiate_without_loops() {
        let mut iac = TelnetIacMachine::new("xterm-256color", 80, 24);
        // Proactive handshake advertises WILL NAWS, WILL TTYPE, WILL SGA, DO SGA
        let init = iac.initial_handshake();
        assert_eq!(
            init,
            vec![
                IAC, WILL, OPT_NAWS, IAC, WILL, OPT_TTYPE, IAC, WILL, OPT_SGA, IAC, DO, OPT_SGA
            ]
        );

        // Server agrees with DO NAWS, WILL ECHO, WILL SGA, WILL BINARY, and requests unsupported DO 34 (LINEMODE)
        let out = iac.process_incoming(&[
            IAC, DO, OPT_NAWS, IAC, WILL, OPT_ECHO, IAC, WILL, OPT_SGA, IAC, WILL, OPT_BINARY, IAC,
            DO, 34,
        ]);
        assert!(out.state_changed);
        assert!(iac.remote_echo());
        assert!(iac.negotiated().remote_sga);
        assert!(iac.negotiated().remote_binary);
        assert!(iac.naws_enabled());

        // Notice: WILL NAWS and DO SGA were already sent in initial_handshake -> no duplicate reply!
        let mut expected = encode_naws(80, 24);
        expected.extend_from_slice(&[IAC, DO, OPT_ECHO, IAC, DO, OPT_BINARY, IAC, WONT, 34]);
        assert_eq!(out.responses, expected);

        // Repeated WILL ECHO produces zero response (loop-free)
        let repeat = iac.process_incoming(&[IAC, WILL, OPT_ECHO]);
        assert_eq!(repeat.responses, [] as [u8; 0]);
        assert!(!repeat.state_changed);

        // Server stops ECHO -> client clears remote_echo and confirms DONT ECHO
        let stop_echo = iac.process_incoming(&[IAC, WONT, OPT_ECHO]);
        assert!(!iac.remote_echo());
        assert_eq!(stop_echo.responses, vec![IAC, DONT, OPT_ECHO]);
    }

    #[test]
    fn outgoing_escape_doubles_only_0xff_bytes() {
        assert_eq!(escape_telnet_data(b"hello"), b"hello");
        assert_eq!(
            escape_telnet_data(&[0x41, 0xFF, 0x42, 0xFF]),
            vec![0x41, 0xFF, 0xFF, 0x42, 0xFF, 0xFF]
        );
    }

    #[test]
    fn do_echo_is_refused_ayt_replies_nop_and_oversized_subneg_is_bounded() {
        let mut iac = TelnetIacMachine::new("vt100", 80, 24);

        // Client refuses server asking client to echo remote output (`DO ECHO` -> `WONT ECHO`)
        let echo_req = iac.process_incoming(&[IAC, DO, OPT_ECHO]);
        assert_eq!(echo_req.responses, vec![IAC, WONT, OPT_ECHO]);

        // Server AYT receives NOP keepalive reply
        let ayt = iac.process_incoming(&[IAC, AYT]);
        assert_eq!(ayt.responses, vec![IAC, NOP]);

        // Oversized malformed subnegotiation payload is bounded cleanly and recovers on SE
        let mut flood = vec![IAC, SB, 99];
        flood.extend(std::iter::repeat_n(0x41u8, MAX_SUBNEG_BYTES + 2048));
        flood.extend_from_slice(&[IAC, SE, b'o', b'k']);
        let res = iac.process_incoming(&flood);
        assert_eq!(res.app_data, b"ok");
    }
}
