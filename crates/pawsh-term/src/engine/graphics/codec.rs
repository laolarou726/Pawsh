//! Pure-Rust bounded RFC 4648 base64 and RFC 1950/1951 zlib/DEFLATE decoders.

use super::GraphicsError;

// ============================================================================
// Pure-Rust Base64 Decoder (bounded)
// ============================================================================

/// Decodes standard or URL-safe RFC 4648 base64 (ignoring ASCII whitespace and `=` padding)
/// while enforcing a strict `max_output_bytes` ceiling.
pub fn decode_base64_bounded(
    input: &[u8],
    max_output_bytes: usize,
) -> Result<Vec<u8>, GraphicsError> {
    #[inline]
    const fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }

    let est = ((input.len() / 4).saturating_mul(3) + 3).min(max_output_bytes);
    let mut out = Vec::with_capacity(est);
    let mut buf = 0u32;
    let mut bits = 0u8;
    let mut saw_pad = false;

    for &b in input {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            saw_pad = true;
            continue;
        }
        if saw_pad {
            return Err(GraphicsError::InvalidBase64);
        }
        let Some(v) = val(b) else {
            return Err(GraphicsError::InvalidBase64);
        };
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            if out.len() >= max_output_bytes {
                return Err(GraphicsError::PayloadTooLarge);
            }
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

// ============================================================================
// Pure-Rust RFC 1950 (zlib) + RFC 1951 (DEFLATE) Decompressor (bounded)
// ============================================================================

const MAX_HUFFMAN_BITS: usize = 15;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    bits: u32,
}

impl<'a> BitReader<'a> {
    #[inline]
    const fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            buf: 0,
            bits: 0,
        }
    }

    #[inline]
    fn ensure(&mut self, n: u32) -> Result<(), GraphicsError> {
        while self.bits < n {
            if self.pos >= self.data.len() {
                return Err(GraphicsError::InvalidZlib("unexpected end of bitstream"));
            }
            self.buf |= u64::from(self.data[self.pos]) << self.bits;
            self.pos += 1;
            self.bits += 8;
        }
        Ok(())
    }

    #[inline]
    fn read_bit(&mut self) -> Result<u32, GraphicsError> {
        self.ensure(1)?;
        let bit = (self.buf & 1) as u32;
        self.buf >>= 1;
        self.bits -= 1;
        Ok(bit)
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, GraphicsError> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure(n)?;
        let mask = (1u64 << n) - 1;
        let val = u32::try_from(self.buf & mask)
            .map_err(|_| GraphicsError::InvalidZlib("bit read width exceeds u32"))?;
        self.buf >>= n;
        self.bits -= n;
        Ok(val)
    }

    /// Discards partial bits in the current byte and rewinds any unread whole bytes so
    /// `self.pos` points cleanly at the next byte boundary.
    #[inline]
    fn align_to_byte(&mut self) {
        let whole_unread = (self.bits / 8) as usize;
        self.pos -= whole_unread;
        self.buf = 0;
        self.bits = 0;
    }

    #[inline]
    fn read_aligned_u16_le(&mut self) -> Result<u16, GraphicsError> {
        if self.pos + 2 > self.data.len() {
            return Err(GraphicsError::InvalidZlib("truncated stored block header"));
        }
        let val = u16::from_le_bytes([self.data[self.pos], self.data[self.pos + 1]]);
        self.pos += 2;
        Ok(val)
    }

    #[inline]
    fn read_aligned_u32_be(&mut self) -> Result<u32, GraphicsError> {
        if self.pos + 4 > self.data.len() {
            return Err(GraphicsError::InvalidZlib("truncated zlib trailer"));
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

    #[inline]
    fn read_aligned_slice(&mut self, len: usize) -> Result<&'a [u8], GraphicsError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(GraphicsError::InvalidZlib("stored block overflow"))?;
        if end > self.data.len() {
            return Err(GraphicsError::InvalidZlib("truncated stored block data"));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }
}

struct HuffmanTable {
    counts: [u16; MAX_HUFFMAN_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffmanTable {
    fn build(lengths: &[u8]) -> Result<Self, GraphicsError> {
        let mut counts = [0u16; MAX_HUFFMAN_BITS + 1];
        for &len in lengths {
            let l = usize::from(len);
            if l > MAX_HUFFMAN_BITS {
                return Err(GraphicsError::InvalidZlib("Huffman code length > 15"));
            }
            if l > 0 {
                counts[l] = counts[l]
                    .checked_add(1)
                    .ok_or(GraphicsError::InvalidZlib("Huffman count overflow"))?;
            }
        }

        // Verify tree is not oversubscribed.
        let mut left = 1i32;
        for &c in &counts[1..=MAX_HUFFMAN_BITS] {
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Err(GraphicsError::InvalidZlib("oversubscribed Huffman tree"));
            }
        }

        let mut offsets = [0usize; MAX_HUFFMAN_BITS + 1];
        let mut total = 0usize;
        for bits in 1..=MAX_HUFFMAN_BITS {
            offsets[bits] = total;
            total += usize::from(counts[bits]);
        }

        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            let l = usize::from(len);
            if l > 0 {
                symbols[offsets[l]] = u16::try_from(sym)
                    .map_err(|_| GraphicsError::InvalidZlib("Huffman symbol index overflow"))?;
                offsets[l] += 1;
            }
        }

        Ok(Self { counts, symbols })
    }

    #[inline]
    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, GraphicsError> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0usize;
        for &c in &self.counts[1..=MAX_HUFFMAN_BITS] {
            code |= reader.read_bit()?.cast_signed();
            let count = i32::from(c);
            if code - count < first {
                let offset = usize::try_from(code - first)
                    .map_err(|_| GraphicsError::InvalidZlib("invalid Huffman code offset"))?;
                let idx = index + offset;
                return self
                    .symbols
                    .get(idx)
                    .copied()
                    .ok_or(GraphicsError::InvalidZlib("Huffman index out of range"));
            }
            index += usize::from(c);
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(GraphicsError::InvalidZlib("invalid Huffman code"))
    }
}

fn fixed_huffman_tables() -> (HuffmanTable, HuffmanTable) {
    let mut litlen = [0u8; 288];
    litlen[..=143].fill(8);
    litlen[144..=255].fill(9);
    litlen[256..=279].fill(7);
    litlen[280..=287].fill(8);
    let dist = [5u8; 32];
    (
        HuffmanTable::build(&litlen).expect("valid RFC 1951 fixed lit/len table"),
        HuffmanTable::build(&dist).expect("valid RFC 1951 fixed dist table"),
    )
}

fn decode_dynamic_tables(
    reader: &mut BitReader<'_>,
) -> Result<(HuffmanTable, HuffmanTable), GraphicsError> {
    let hlit = reader.read_bits(5)? as usize + 257;
    let hdist = reader.read_bits(5)? as usize + 1;
    let hclen = reader.read_bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err(GraphicsError::InvalidZlib(
            "dynamic Huffman counts out of range",
        ));
    }

    let mut cl_lengths = [0u8; 19];
    for i in 0..hclen {
        cl_lengths[CODE_LENGTH_ORDER[i]] = u8::try_from(reader.read_bits(3)?).unwrap_or(0);
    }
    let cl_table = HuffmanTable::build(&cl_lengths)?;

    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_table.decode(reader)?;
        match sym {
            0..=15 => lengths.push(u8::try_from(sym).unwrap_or(0)),
            16 => {
                let prev = *lengths.last().ok_or(GraphicsError::InvalidZlib(
                    "repeat code 16 with no previous length",
                ))?;
                let repeat = reader.read_bits(2)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(GraphicsError::InvalidZlib("code length repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = reader.read_bits(3)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(GraphicsError::InvalidZlib("zero repeat 17 overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = reader.read_bits(7)? as usize + 11;
                if lengths.len() + repeat > total {
                    return Err(GraphicsError::InvalidZlib("zero repeat 18 overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err(GraphicsError::InvalidZlib("invalid code-length symbol")),
        }
    }

    if lengths.get(256).copied().unwrap_or(0) == 0 {
        return Err(GraphicsError::InvalidZlib(
            "missing end-of-block symbol 256",
        ));
    }

    let litlen_table = HuffmanTable::build(&lengths[..hlit])?;
    let dist_table = HuffmanTable::build(&lengths[hlit..])?;
    Ok((litlen_table, dist_table))
}

fn inflate_huffman_block(
    reader: &mut BitReader<'_>,
    litlen: &HuffmanTable,
    dist: &HuffmanTable,
    out: &mut Vec<u8>,
    max_output_bytes: usize,
) -> Result<(), GraphicsError> {
    loop {
        let sym = litlen.decode(reader)?;
        match sym {
            0..=255 => {
                if out.len() >= max_output_bytes {
                    return Err(GraphicsError::DecompressionLimitExceeded);
                }
                out.push(u8::try_from(sym).unwrap_or(0));
            }
            256 => return Ok(()),
            257..=285 => {
                let len_idx = usize::from(sym - 257);
                let extra_len = reader.read_bits(u32::from(LEN_EXTRA[len_idx]))? as usize;
                let match_len = usize::from(LEN_BASE[len_idx]) + extra_len;

                let dist_sym = dist.decode(reader)?;
                if dist_sym >= 30 {
                    return Err(GraphicsError::InvalidZlib("invalid distance symbol"));
                }
                let dist_idx = usize::from(dist_sym);
                let extra_dist = reader.read_bits(u32::from(DIST_EXTRA[dist_idx]))? as usize;
                let distance = usize::from(DIST_BASE[dist_idx]) + extra_dist;

                if distance == 0 || distance > out.len() {
                    return Err(GraphicsError::InvalidZlib(
                        "LZ77 distance before start of output",
                    ));
                }
                let next_len = out
                    .len()
                    .checked_add(match_len)
                    .ok_or(GraphicsError::DecompressionLimitExceeded)?;
                if next_len > max_output_bytes {
                    return Err(GraphicsError::DecompressionLimitExceeded);
                }

                // Byte-by-byte copy handles overlapping RLE (`distance < match_len`) safely.
                out.reserve(match_len);
                for _ in 0..match_len {
                    let b = out[out.len() - distance];
                    out.push(b);
                }
            }
            _ => return Err(GraphicsError::InvalidZlib("invalid literal/length symbol")),
        }
    }
}

/// Computes RFC 1950 Adler-32 checksum over `bytes`.
#[inline]
pub(crate) fn adler32(bytes: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for chunk in bytes.chunks(5_552) {
        for &b in chunk {
            s1 += u32::from(b);
            s2 += s1;
        }
        s1 %= MOD;
        s2 %= MOD;
    }
    (s2 << 16) | s1
}

/// Decompresses an RFC 1950 zlib stream with an exact `max_output_bytes` ceiling enforced
/// inside the LZ77 copy loop (preventing decompression bombs from allocating excessive RAM).
pub fn decompress_zlib_bounded(
    input: &[u8],
    max_output_bytes: usize,
) -> Result<Vec<u8>, GraphicsError> {
    if input.len() < 6 {
        return Err(GraphicsError::InvalidZlib("zlib stream too short"));
    }
    let cmf = input[0];
    let flg = input[1];
    if (cmf & 0x0F) != 8 {
        return Err(GraphicsError::InvalidZlib("unsupported compression method"));
    }
    if (cmf >> 4) > 7 {
        return Err(GraphicsError::InvalidZlib("invalid zlib window size"));
    }
    if !((u16::from(cmf) << 8) | u16::from(flg)).is_multiple_of(31) {
        return Err(GraphicsError::InvalidZlib("zlib header check bits failed"));
    }
    if (flg & 0x20) != 0 {
        return Err(GraphicsError::InvalidZlib(
            "preset zlib dictionary unsupported",
        ));
    }

    let mut reader = BitReader::new(&input[2..]);
    let mut out = Vec::with_capacity((input.len().saturating_mul(2)).min(max_output_bytes));

    loop {
        let bfinal = reader.read_bit()?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                reader.align_to_byte();
                let len = reader.read_aligned_u16_le()?;
                let nlen = reader.read_aligned_u16_le()?;
                if len != !nlen {
                    return Err(GraphicsError::InvalidZlib("stored block LEN/NLEN mismatch"));
                }
                let block_len = usize::from(len);
                let next_len = out
                    .len()
                    .checked_add(block_len)
                    .ok_or(GraphicsError::DecompressionLimitExceeded)?;
                if next_len > max_output_bytes {
                    return Err(GraphicsError::DecompressionLimitExceeded);
                }
                let slice = reader.read_aligned_slice(block_len)?;
                out.extend_from_slice(slice);
            }
            1 => {
                let (litlen, dist) = fixed_huffman_tables();
                inflate_huffman_block(&mut reader, &litlen, &dist, &mut out, max_output_bytes)?;
            }
            2 => {
                let (litlen, dist) = decode_dynamic_tables(&mut reader)?;
                inflate_huffman_block(&mut reader, &litlen, &dist, &mut out, max_output_bytes)?;
            }
            _ => return Err(GraphicsError::InvalidZlib("reserved DEFLATE block type 3")),
        }

        if bfinal != 0 {
            break;
        }
    }

    reader.align_to_byte();
    let expected_adler = reader.read_aligned_u32_be()?;
    let actual_adler = adler32(&out);
    if expected_adler != actual_adler {
        return Err(GraphicsError::InvalidZlib("Adler-32 checksum mismatch"));
    }

    Ok(out)
}
