//! Pure-Rust SFTP v3 (`draft-ietf-secsh-filexfer-02`) binary packet framing and codec.
//!
//! Operates directly over any `AsyncRead + AsyncWrite` stream (including `russh::ChannelStream`
//! after requesting the `"sftp"` subsystem), with zero extra crate dependencies.

use bytes::{Buf, Bytes, BytesMut};
use std::collections::HashMap;
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// SFTP protocol version negotiated with OpenSSH and standard SFTP servers.
pub const SFTP_PROTOCOL_VERSION: u32 = 3;

/// Hard maximum packet size accepted from peer (4 MiB) to defend against corrupted frames.
pub const MAX_SFTP_PACKET_LEN: usize = 4 * 1024 * 1024;

// --- SFTP v3 packet type identifiers ---
pub const SSH_FXP_INIT: u8 = 1;
pub const SSH_FXP_VERSION: u8 = 2;
pub const SSH_FXP_OPEN: u8 = 3;
pub const SSH_FXP_CLOSE: u8 = 4;
pub const SSH_FXP_READ: u8 = 5;
pub const SSH_FXP_WRITE: u8 = 6;
pub const SSH_FXP_LSTAT: u8 = 7;
pub const SSH_FXP_FSTAT: u8 = 8;
pub const SSH_FXP_SETSTAT: u8 = 9;
pub const SSH_FXP_FSETSTAT: u8 = 10;
pub const SSH_FXP_OPENDIR: u8 = 11;
pub const SSH_FXP_READDIR: u8 = 12;
pub const SSH_FXP_REMOVE: u8 = 13;
pub const SSH_FXP_MKDIR: u8 = 14;
pub const SSH_FXP_RMDIR: u8 = 15;
pub const SSH_FXP_REALPATH: u8 = 16;
pub const SSH_FXP_STAT: u8 = 17;
pub const SSH_FXP_RENAME: u8 = 18;
pub const SSH_FXP_READLINK: u8 = 19;
pub const SSH_FXP_SYMLINK: u8 = 20;
pub const SSH_FXP_STATUS: u8 = 101;
pub const SSH_FXP_HANDLE: u8 = 102;
pub const SSH_FXP_DATA: u8 = 103;
pub const SSH_FXP_NAME: u8 = 104;
pub const SSH_FXP_ATTRS: u8 = 105;
pub const SSH_FXP_EXTENDED: u8 = 200;
pub const SSH_FXP_EXTENDED_REPLY: u8 = 201;

// --- SFTP v3 status codes ---
pub const SSH_FX_OK: u32 = 0;
pub const SSH_FX_EOF: u32 = 1;
pub const SSH_FX_NO_SUCH_FILE: u32 = 2;
pub const SSH_FX_PERMISSION_DENIED: u32 = 3;
pub const SSH_FX_FAILURE: u32 = 4;
pub const SSH_FX_BAD_MESSAGE: u32 = 5;
pub const SSH_FX_NO_CONNECTION: u32 = 6;
pub const SSH_FX_CONNECTION_LOST: u32 = 7;
pub const SSH_FX_OP_UNSUPPORTED: u32 = 8;

// --- SFTP v3 open flags ---
pub const SSH_FXF_READ: u32 = 0x0000_0001;
pub const SSH_FXF_WRITE: u32 = 0x0000_0002;
pub const SSH_FXF_APPEND: u32 = 0x0000_0004;
pub const SSH_FXF_CREAT: u32 = 0x0000_0008;
pub const SSH_FXF_TRUNC: u32 = 0x0000_0010;
pub const SSH_FXF_EXCL: u32 = 0x0000_0020;

// --- SFTP v3 file attribute presence flags ---
pub const SSH_FILEXFER_ATTR_SIZE: u32 = 0x0000_0001;
pub const SSH_FILEXFER_ATTR_UIDGID: u32 = 0x0000_0002;
pub const SSH_FILEXFER_ATTR_PERMISSIONS: u32 = 0x0000_0004;
pub const SSH_FILEXFER_ATTR_ACMODTIME: u32 = 0x0000_0008;
pub const SSH_FILEXFER_ATTR_EXTENDED: u32 = 0x8000_0000;

/// OpenSSH atomic POSIX rename extension (`posix-rename@openssh.com`).
pub const EXT_POSIX_RENAME: &str = "posix-rename@openssh.com";

/// Server-side file data copy extension (`copy-data`, OpenSSH & `draft-ietf-secsh-filexfer-extensions-00`).
pub const EXT_COPY_DATA: &str = "copy-data";

/// Server-side file checksum extension by path (`check-file-name`).
pub const EXT_CHECK_FILE_NAME: &str = "check-file-name";

/// Server-side file checksum extension by open handle (`check-file-handle`).
pub const EXT_CHECK_FILE_HANDLE: &str = "check-file-handle";

/// SFTP v3 wire-level file attributes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileAttributes {
    pub size: Option<u64>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub permissions: Option<u32>,
    pub atime: Option<u32>,
    pub mtime: Option<u32>,
}

impl FileAttributes {
    pub fn with_permissions(mode: u32) -> Self {
        Self {
            permissions: Some(mode),
            ..Default::default()
        }
    }

    pub fn with_uid_gid(uid: u32, gid: u32) -> Self {
        Self {
            uid: Some(uid),
            gid: Some(gid),
            ..Default::default()
        }
    }
}

/// Raw decoded SFTP packet (`packet_type` + remaining payload bytes).
#[derive(Clone, Debug)]
pub struct RawPacket {
    pub packet_type: u8,
    pub payload: Bytes,
}

/// Decoded `SSH_FXP_STATUS` payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusPayload {
    pub code: u32,
    pub message: String,
    pub language: String,
}

/// Decoded entry from `SSH_FXP_NAME`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameEntry {
    pub filename: String,
    pub longname: String,
    pub attrs: FileAttributes,
}

/// Negotiated `SSH_FXP_VERSION` metadata.
#[derive(Clone, Debug)]
pub struct ServerVersion {
    pub version: u32,
    pub extensions: HashMap<String, Vec<u8>>,
}

impl ServerVersion {
    pub fn has_extension(&self, name: &str) -> bool {
        self.extensions.contains_key(name)
    }

    pub fn supports_posix_rename(&self) -> bool {
        self.has_extension(EXT_POSIX_RENAME)
    }

    pub fn supports_copy_data(&self) -> bool {
        self.has_extension(EXT_COPY_DATA)
    }

    pub fn supports_check_file_name(&self) -> bool {
        self.has_extension(EXT_CHECK_FILE_NAME)
    }

    pub fn supports_check_file_handle(&self) -> bool {
        self.has_extension(EXT_CHECK_FILE_HANDLE)
    }
}

/// Builds an SFTP wire packet with its 4-byte length prefix pre-reserved.
pub struct PacketWriter {
    buf: Vec<u8>,
}

impl PacketWriter {
    pub fn new(packet_type: u8) -> Self {
        let mut buf = Vec::with_capacity(64);
        buf.extend_from_slice(&0u32.to_be_bytes()); // length placeholder
        buf.push(packet_type);
        Self { buf }
    }

    pub fn with_capacity(packet_type: u8, payload_cap: usize) -> Self {
        let mut buf = Vec::with_capacity(5 + payload_cap);
        buf.extend_from_slice(&0u32.to_be_bytes());
        buf.push(packet_type);
        Self { buf }
    }

    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_bytes(&mut self, data: &[u8]) {
        self.write_u32(u32::try_from(data.len()).unwrap_or(u32::MAX));
        self.buf.extend_from_slice(data);
    }

    pub fn write_str(&mut self, s: &str) {
        self.write_bytes(s.as_bytes());
    }

    pub fn write_attrs(&mut self, attrs: &FileAttributes) {
        let mut flags = 0u32;
        if attrs.size.is_some() {
            flags |= SSH_FILEXFER_ATTR_SIZE;
        }
        if attrs.uid.is_some() && attrs.gid.is_some() {
            flags |= SSH_FILEXFER_ATTR_UIDGID;
        }
        if attrs.permissions.is_some() {
            flags |= SSH_FILEXFER_ATTR_PERMISSIONS;
        }
        if attrs.atime.is_some() && attrs.mtime.is_some() {
            flags |= SSH_FILEXFER_ATTR_ACMODTIME;
        }
        self.write_u32(flags);
        if let Some(size) = attrs.size {
            self.write_u64(size);
        }
        if let (Some(uid), Some(gid)) = (attrs.uid, attrs.gid) {
            self.write_u32(uid);
            self.write_u32(gid);
        }
        if let Some(perms) = attrs.permissions {
            self.write_u32(perms);
        }
        if let (Some(atime), Some(mtime)) = (attrs.atime, attrs.mtime) {
            self.write_u32(atime);
            self.write_u32(mtime);
        }
    }

    /// Finalizes the 4-byte big-endian length header and returns the framed wire bytes.
    pub fn finish(mut self) -> Vec<u8> {
        let body_len = u32::try_from(self.buf.len() - 4).unwrap_or(u32::MAX);
        self.buf[..4].copy_from_slice(&body_len.to_be_bytes());
        self.buf
    }
}

/// Bounds-checked reader for an SFTP packet payload.
pub struct PacketReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> PacketReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn read_u32(&mut self) -> io::Result<u32> {
        if self.remaining() < 4 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "SFTP packet truncated reading u32",
            ));
        }
        let val = u32::from_be_bytes([
            self.data[self.pos],
            self.data[self.pos + 1],
            self.data[self.pos + 2],
            self.data[self.pos + 3],
        ]);
        self.pos += 4;
        Ok(val)
    }

    pub fn read_u64(&mut self) -> io::Result<u64> {
        if self.remaining() < 8 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "SFTP packet truncated reading u64",
            ));
        }
        let val = u64::from_be_bytes([
            self.data[self.pos],
            self.data[self.pos + 1],
            self.data[self.pos + 2],
            self.data[self.pos + 3],
            self.data[self.pos + 4],
            self.data[self.pos + 5],
            self.data[self.pos + 6],
            self.data[self.pos + 7],
        ]);
        self.pos += 8;
        Ok(val)
    }

    /// Reads a length-prefixed byte slice directly from the packet buffer without copying.
    pub fn read_bytes_slice(&mut self) -> io::Result<&'a [u8]> {
        let len = self.read_u32()? as usize;
        if len > self.remaining() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!(
                    "SFTP string/bytes length {len} exceeds remaining {} bytes",
                    self.remaining()
                ),
            ));
        }
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    pub fn read_bytes(&mut self) -> io::Result<Vec<u8>> {
        self.read_bytes_slice().map(<[u8]>::to_vec)
    }

    pub fn read_str(&mut self) -> io::Result<String> {
        let raw = self.read_bytes_slice()?;
        Ok(String::from_utf8_lossy(raw).into_owned())
    }

    pub fn read_attrs(&mut self) -> io::Result<FileAttributes> {
        let flags = self.read_u32()?;
        let mut attrs = FileAttributes::default();
        if (flags & SSH_FILEXFER_ATTR_SIZE) != 0 {
            attrs.size = Some(self.read_u64()?);
        }
        if (flags & SSH_FILEXFER_ATTR_UIDGID) != 0 {
            attrs.uid = Some(self.read_u32()?);
            attrs.gid = Some(self.read_u32()?);
        }
        if (flags & SSH_FILEXFER_ATTR_PERMISSIONS) != 0 {
            attrs.permissions = Some(self.read_u32()?);
        }
        if (flags & SSH_FILEXFER_ATTR_ACMODTIME) != 0 {
            attrs.atime = Some(self.read_u32()?);
            attrs.mtime = Some(self.read_u32()?);
        }
        if (flags & SSH_FILEXFER_ATTR_EXTENDED) != 0 {
            let count = self.read_u32()?;
            for _ in 0..count {
                let _ext_type = self.read_bytes_slice()?;
                let _ext_data = self.read_bytes_slice()?;
            }
        }
        Ok(attrs)
    }

    pub fn read_status(&mut self) -> io::Result<StatusPayload> {
        let code = self.read_u32()?;
        // Some minimal SFTP v2/v3 servers omit message/language on OK; handle gracefully.
        let message = if self.remaining() >= 4 {
            self.read_str()?
        } else {
            String::new()
        };
        let language = if self.remaining() >= 4 {
            self.read_str()?
        } else {
            String::new()
        };
        Ok(StatusPayload {
            code,
            message,
            language,
        })
    }

    pub fn read_name_list(&mut self) -> io::Result<Vec<NameEntry>> {
        let count = self.read_u32()? as usize;
        let mut entries = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let filename = self.read_str()?;
            let longname = self.read_str()?;
            let attrs = self.read_attrs()?;
            entries.push(NameEntry {
                filename,
                longname,
                attrs,
            });
        }
        Ok(entries)
    }
}

/// Initial allocation ceiling for incoming packets before growing lazily,
/// preventing malformed huge headers from pre-allocating 4 MiB before hitting EOF.
const INITIAL_PACKET_ALLOC_CAP: usize = 128 * 1024;

/// Reads a single framed SFTP packet from `reader` without redundant zero-fills or payload copies.
pub async fn read_packet<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<RawPacket> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let packet_len = u32::from_be_bytes(len_buf) as usize;
    if packet_len == 0 || packet_len > MAX_SFTP_PACKET_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid SFTP packet length: {packet_len}"),
        ));
    }

    let mut buf = BytesMut::with_capacity(packet_len.min(INITIAL_PACKET_ALLOC_CAP));
    let mut limited = reader.take(packet_len as u64);
    while buf.len() < packet_len {
        if buf.len() == buf.capacity() {
            buf.reserve((packet_len - buf.len()).min(INITIAL_PACKET_ALLOC_CAP));
        }
        let n = limited.read_buf(&mut buf).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF while reading SFTP packet body",
            ));
        }
    }

    let mut payload = buf.freeze();
    let packet_type = payload.get_u8();
    Ok(RawPacket {
        packet_type,
        payload,
    })
}

/// Writes a framed SFTP packet returned by [`PacketWriter::finish`] to `writer`.
pub async fn write_packet<W: AsyncWrite + Unpin>(writer: &mut W, framed: &[u8]) -> io::Result<()> {
    writer.write_all(framed).await?;
    writer.flush().await
}

/// Decodes an `SSH_FXP_VERSION` payload into [`ServerVersion`].
pub fn decode_server_version(payload: &[u8]) -> io::Result<ServerVersion> {
    let mut reader = PacketReader::new(payload);
    let version = reader.read_u32()?;
    let mut extensions = HashMap::new();
    while reader.remaining() >= 4 {
        let name = reader.read_str()?;
        let data = reader.read_bytes()?;
        extensions.insert(name, data);
    }
    Ok(ServerVersion {
        version,
        extensions,
    })
}

/// Encodes `SSH_FXP_INIT` requesting SFTP v3.
pub fn encode_init() -> Vec<u8> {
    let mut w = PacketWriter::new(SSH_FXP_INIT);
    w.write_u32(SFTP_PROTOCOL_VERSION);
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attrs_and_name_list_roundtrip() {
        let attrs = FileAttributes {
            size: Some(123_456),
            uid: Some(1000),
            gid: Some(1000),
            permissions: Some(0o100644),
            atime: Some(1_700_000_000),
            mtime: Some(1_700_000_123),
        };
        let mut w = PacketWriter::new(SSH_FXP_NAME);
        w.write_u32(7); // request_id
        w.write_u32(1); // count
        w.write_str("hello.txt");
        w.write_str("-rw-r--r-- 1 dev dev 123456 hello.txt");
        w.write_attrs(&attrs);
        let framed = w.finish();

        let body_len = u32::from_be_bytes([framed[0], framed[1], framed[2], framed[3]]) as usize;
        assert_eq!(body_len, framed.len() - 4);
        assert_eq!(framed[4], SSH_FXP_NAME);

        let mut r = PacketReader::new(&framed[5..]);
        assert_eq!(r.read_u32().unwrap(), 7);
        let entries = r.read_name_list().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].filename, "hello.txt");
        assert_eq!(entries[0].attrs, attrs);
    }

    #[test]
    fn server_version_parses_extensions() {
        let mut w = PacketWriter::new(SSH_FXP_VERSION);
        w.write_u32(3);
        w.write_str(EXT_POSIX_RENAME);
        w.write_str("1");
        let framed = w.finish();
        let ver = decode_server_version(&framed[5..]).unwrap();
        assert_eq!(ver.version, 3);
        assert!(ver.supports_posix_rename());
    }

    #[tokio::test]
    async fn read_packet_handles_back_to_back_large_and_minimal_frames_without_overread() {
        use tokio::io::BufReader;

        let mut wire = Vec::new();

        // Packet 1: minimal 1-byte body (packet_type only, empty payload).
        wire.extend_from_slice(&PacketWriter::new(SSH_FXP_INIT).finish());

        // Packet 2: 32 KiB DATA payload.
        let chunk: Vec<u8> = (0usize..(32 * 1024))
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        let mut w2 = PacketWriter::with_capacity(SSH_FXP_DATA, chunk.len() + 8);
        w2.write_u32(42);
        w2.write_bytes(&chunk);
        wire.extend_from_slice(&w2.finish());

        // Packet 3: large >128 KiB payload exercising lazy reserve growth.
        let big: Vec<u8> = (0usize..(180 * 1024))
            .map(|i| u8::try_from((i * 7) % 253).unwrap())
            .collect();
        let mut w3 = PacketWriter::with_capacity(SSH_FXP_DATA, big.len() + 8);
        w3.write_u32(43);
        w3.write_bytes(&big);
        wire.extend_from_slice(&w3.finish());

        let mut reader = BufReader::with_capacity(64 * 1024, io::Cursor::new(wire));

        let p1 = read_packet(&mut reader).await.unwrap();
        assert_eq!(p1.packet_type, SSH_FXP_INIT);
        assert!(p1.payload.is_empty());

        let p2 = read_packet(&mut reader).await.unwrap();
        assert_eq!(p2.packet_type, SSH_FXP_DATA);
        let mut r2 = PacketReader::new(&p2.payload);
        assert_eq!(r2.read_u32().unwrap(), 42);
        assert_eq!(r2.read_bytes_slice().unwrap(), chunk.as_slice());

        let p3 = read_packet(&mut reader).await.unwrap();
        assert_eq!(p3.packet_type, SSH_FXP_DATA);
        let mut r3 = PacketReader::new(&p3.payload);
        assert_eq!(r3.read_u32().unwrap(), 43);
        assert_eq!(r3.read_bytes_slice().unwrap(), big.as_slice());

        // Stream is exhausted cleanly.
        let eof_err = read_packet(&mut reader).await.unwrap_err();
        assert_eq!(eof_err.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[tokio::test]
    async fn read_packet_rejects_zero_oversized_and_truncated_frames() {
        let mut zero_len = io::Cursor::new(0u32.to_be_bytes().to_vec());
        let err = read_packet(&mut zero_len).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        let over = (u32::try_from(MAX_SFTP_PACKET_LEN).unwrap() + 1)
            .to_be_bytes()
            .to_vec();
        let mut over_len = io::Cursor::new(over);
        let err = read_packet(&mut over_len).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // Header claims 100 bytes, stream only has 5.
        let mut truncated = Vec::new();
        truncated.extend_from_slice(&100u32.to_be_bytes());
        truncated.extend_from_slice(&[SSH_FXP_DATA, 0, 0, 0, 1]);
        let mut cur = io::Cursor::new(truncated);
        let err = read_packet(&mut cur).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }
}
