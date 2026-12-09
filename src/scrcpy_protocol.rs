//! Wire format of the scrcpy video socket.
//!
//! The device sends a fixed 12-byte metadata header (codec id, width, height,
//! all big endian), then a sequence of packets. Each packet is a 12-byte frame
//! header followed by the raw payload produced by `MediaCodec`:
//!
//! ```text
//! [ PTS + flags: u64 ][ packet size: u32 ][ payload ... ]
//! ```
//!
//! The most significant bits of the first word are flags, not timestamp, so
//! they are masked off before the PTS is exposed. Everything arrives from a
//! socket and is therefore untrusted: parsers return `None` on short input and
//! never panic.
//!
//! Sources: scrcpy `doc/develop.md` (protocol), `app/src/demuxer.c` and
//! `server/src/main/java/com/genymobile/scrcpy/device/Streamer.java` (flags).

/// Codec id for H.264, fourcc `"h264"` (scrcpy `app/src/demuxer.c`).
const CODEC_ID_H264: u32 = 0x68323634;
/// Codec id for H.265/HEVC, fourcc `"h265"`.
const CODEC_ID_H265: u32 = 0x68323635;
/// Codec id for AV1, fourcc `"av1"`.
const CODEC_ID_AV1: u32 = 0x00617631;

/// Size of the metadata header at the start of the video socket.
const VIDEO_HEADER_SIZE: usize = 12;
/// Size of the frame header preceding every media packet.
const FRAME_HEADER_SIZE: usize = 12;

/// Session packet flag (bit 63), from `PACKET_FLAG_SESSION` in Streamer.java.
///
/// A session packet is a 12-byte video-size header, not media; the demuxer
/// tells it apart by the MSB. This parser has no session output, so it rejects
/// such packets instead of misreading the video size as a payload length.
const PACKET_FLAG_SESSION: u64 = 1 << 63;
/// Config packet flag (bit 62), `PACKET_FLAG_CONFIG` in Streamer.java and
/// `SC_PACKET_FLAG_CONFIG` in demuxer.c.
const PACKET_FLAG_CONFIG: u64 = 1 << 62;
/// Key frame flag (bit 61), `PACKET_FLAG_KEY_FRAME` in Streamer.java and
/// `SC_PACKET_FLAG_KEY_FRAME` in demuxer.c.
const PACKET_FLAG_KEY_FRAME: u64 = 1 << 61;
/// PTS mask (the low 61 bits), `SC_PACKET_PTS_MASK` in demuxer.c.
const PACKET_PTS_MASK: u64 = PACKET_FLAG_KEY_FRAME - 1;

/// Metadata sent once at the start of the video stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoHeader {
    pub codec: u32,
    pub width: u32,
    pub height: u32,
}

/// Parse the 12-byte video metadata header, returning it and the bytes used.
///
/// Zero dimensions are rejected: they cannot describe a frame and the scrcpy
/// client refuses them too ("Invalid session video size" in demuxer.c).
pub fn parse_video_header(bytes: &[u8]) -> Option<(VideoHeader, usize)> {
    let codec = read_u32_be(bytes)?;
    let width = read_u32_be(bytes.get(4..)?)?;
    let height = read_u32_be(bytes.get(8..)?)?;
    if width == 0 || height == 0 {
        return None;
    }
    Some((
        VideoHeader {
            codec,
            width,
            height,
        },
        VIDEO_HEADER_SIZE,
    ))
}

/// Human-readable name for the video codec ids the server sends.
pub fn codec_name(codec: u32) -> &'static str {
    match codec {
        CODEC_ID_H264 => "H.264",
        CODEC_ID_H265 => "H.265",
        CODEC_ID_AV1 => "AV1",
        // Includes VP8/VP9 and the audio ids: not decoded by this milestone.
        _ => "unknown",
    }
}

/// What a media packet carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketKind {
    /// Codec configuration (SPS/PPS and similar), not a frame.
    Config,
    /// A key frame, decodable on its own.
    Key,
    /// A delta frame, decodable after the previous one.
    Delta,
}

/// One demuxed media packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoPacket {
    pub pts: u64,
    pub kind: PacketKind,
    pub data: Vec<u8>,
}

/// Parse one frame header and its payload, returning the packet and bytes used.
///
/// Returns `None` when the buffer is shorter than the declared packet, and for
/// session or zero-length packets, which carry no media (scrcpy rejects a zero
/// length as invalid).
pub fn parse_packet(bytes: &[u8]) -> Option<(VideoPacket, usize)> {
    let pts_flags = read_u64_be(bytes)?;
    let size = read_u32_be(bytes.get(8..)?)? as usize;

    if pts_flags & PACKET_FLAG_SESSION != 0 {
        // Session headers carry width/height in the "size" field.
        return None;
    }
    if size == 0 {
        // scrcpy demuxer.c: "Invalid packet length: 0".
        return None;
    }

    // Declared size is untrusted; a huge value must not overflow or panic.
    let end = FRAME_HEADER_SIZE.checked_add(size)?;
    let payload = bytes.get(FRAME_HEADER_SIZE..end)?;

    let kind = if pts_flags & PACKET_FLAG_CONFIG != 0 {
        PacketKind::Config
    } else if pts_flags & PACKET_FLAG_KEY_FRAME != 0 {
        PacketKind::Key
    } else {
        PacketKind::Delta
    };

    Some((
        VideoPacket {
            // The flag bits live inside the PTS word; they are not timestamp.
            pts: pts_flags & PACKET_PTS_MASK,
            kind,
            data: payload.to_vec(),
        },
        end,
    ))
}

/// Whether `data` starts with an Annex B start code (`00 00 01` or `00 00 00 01`).
pub fn is_annex_b(data: &[u8]) -> bool {
    matches!(data, [0, 0, 0, 1, ..] | [0, 0, 1, ..])
}

/// Read a big-endian `u32` from the start of `bytes`.
fn read_u32_be(bytes: &[u8]) -> Option<u32> {
    match bytes {
        [a, b, c, d, ..] => Some(u32::from_be_bytes([*a, *b, *c, *d])),
        _ => None,
    }
}

/// Read a big-endian `u64` from the start of `bytes`.
fn read_u64_be(bytes: &[u8]) -> Option<u64> {
    match bytes {
        [a, b, c, d, e, f, g, h, ..] => Some(u64::from_be_bytes([*a, *b, *c, *d, *e, *f, *g, *h])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(pts_flags: u64, size: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&pts_flags.to_be_bytes());
        bytes.extend_from_slice(&size.to_be_bytes());
        bytes
    }

    fn packet(pts_flags: u64, payload: &[u8]) -> Vec<u8> {
        let mut bytes = header(pts_flags, payload.len() as u32);
        bytes.extend_from_slice(payload);
        bytes
    }

    #[test]
    fn parses_the_video_metadata_header() {
        let bytes = [
            0x68, 0x32, 0x36, 0x34, // "h264"
            0x00, 0x00, 0x04, 0x38, // width 1080
            0x00, 0x00, 0x07, 0x80, // height 1920
        ];
        let (header, consumed) = parse_video_header(&bytes).unwrap();
        assert_eq!(header.codec, 0x68323634);
        assert_eq!(header.width, 1080);
        assert_eq!(header.height, 1920);
        assert_eq!(consumed, 12);
    }

    #[test]
    fn ignores_bytes_after_the_metadata_header() {
        let mut bytes = [0x00, 0x61, 0x76, 0x31, 0, 0, 0, 2, 0, 0, 0, 3].to_vec();
        bytes.extend_from_slice(b"trailing");
        let (header, consumed) = parse_video_header(&bytes).unwrap();
        assert_eq!(header.codec, CODEC_ID_AV1);
        assert_eq!(header.width, 2);
        assert_eq!(header.height, 3);
        assert_eq!(consumed, 12);
    }

    #[test]
    fn rejects_short_headers() {
        let full = [0u8; 12];
        for len in 0..12 {
            assert_eq!(parse_video_header(&full[..len]), None);
        }
        assert_eq!(parse_video_header(&[]), None);
    }

    #[test]
    fn rejects_zero_dimensions() {
        let mut bytes = [0u8; 12];
        bytes[..4].copy_from_slice(&CODEC_ID_H264.to_be_bytes());
        assert_eq!(parse_video_header(&bytes), None);
    }

    #[test]
    fn names_every_codec_the_server_sends() {
        assert_eq!(codec_name(0x68323634), "H.264");
        assert_eq!(codec_name(0x68323635), "H.265");
        assert_eq!(codec_name(0x00617631), "AV1");
        assert_eq!(codec_name(0), "unknown");
        // VP8 is a valid scrcpy video id, but outside this milestone.
        assert_eq!(codec_name(0x00767038), "unknown");
    }

    #[test]
    fn parses_a_config_packet() {
        let payload = [0x67, 0x42, 0x00, 0x1e];
        let bytes = packet(PACKET_FLAG_CONFIG, &payload);
        let (packet, consumed) = parse_packet(&bytes).unwrap();
        assert_eq!(packet.kind, PacketKind::Config);
        // Config packets carry no timestamp (Streamer.java writes only the flag).
        assert_eq!(packet.pts, 0);
        assert_eq!(packet.data, payload.to_vec());
        assert_eq!(consumed, 12 + payload.len());
    }

    #[test]
    fn parses_a_key_frame_and_strips_flags_from_the_pts() {
        let pts = 0x0102_0304;
        let bytes = packet(PACKET_FLAG_KEY_FRAME | pts, &[0x65, 0x88]);
        let (packet, _) = parse_packet(&bytes).unwrap();
        assert_eq!(packet.kind, PacketKind::Key);
        assert_eq!(packet.pts, pts);
    }

    #[test]
    fn parses_a_delta_frame() {
        let bytes = packet(90_000, &[0x41, 0x9a]);
        let (packet, _) = parse_packet(&bytes).unwrap();
        assert_eq!(packet.kind, PacketKind::Delta);
        assert_eq!(packet.pts, 90_000);
    }

    #[test]
    fn keeps_only_the_low_61_bits_of_the_pts() {
        let bytes = packet(PACKET_FLAG_KEY_FRAME | PACKET_PTS_MASK, &[0x00]);
        let (packet, _) = parse_packet(&bytes).unwrap();
        assert_eq!(packet.pts, PACKET_PTS_MASK);
    }

    #[test]
    fn rejects_a_truncated_packet() {
        let mut bytes = header(0, 10);
        bytes.extend_from_slice(&[1, 2, 3]); // only 3 of the 10 declared bytes
        assert_eq!(parse_packet(&bytes), None);
        // A huge declared size must not overflow or allocate.
        assert_eq!(parse_packet(&header(0, u32::MAX)), None);
    }

    #[test]
    fn rejects_a_short_frame_header() {
        let full = header(0, 1);
        for len in 0..12 {
            assert_eq!(parse_packet(&full[..len]), None);
        }
        assert_eq!(parse_packet(b"garbage"), None);
    }

    #[test]
    fn rejects_zero_size_packets() {
        assert_eq!(parse_packet(&header(0, 0)), None);
        assert_eq!(parse_packet(&header(PACKET_FLAG_KEY_FRAME, 0)), None);
    }

    #[test]
    fn rejects_session_packets() {
        // First byte 0x80: a session header carrying width/height.
        assert_eq!(parse_packet(&header(PACKET_FLAG_SESSION, 1920)), None);
    }

    #[test]
    fn reports_only_the_bytes_of_one_packet() {
        let mut bytes = packet(PACKET_FLAG_KEY_FRAME | 7, &[0xaa, 0xbb]);
        bytes.extend_from_slice(&packet(8, &[0xcc]));
        let (first, consumed) = parse_packet(&bytes).unwrap();
        assert_eq!(first.pts, 7);
        assert_eq!(first.data, vec![0xaa, 0xbb]);
        let (second, _) = parse_packet(&bytes[consumed..]).unwrap();
        assert_eq!(second.pts, 8);
        assert_eq!(second.data, vec![0xcc]);
    }

    #[test]
    fn detects_annex_b_start_codes() {
        assert!(is_annex_b(&[0, 0, 0, 1, 0x67]));
        assert!(is_annex_b(&[0, 0, 1, 0x68]));
        assert!(is_annex_b(&[0, 0, 1]));
        assert!(!is_annex_b(&[0, 0, 0, 0, 1]));
        assert!(!is_annex_b(&[0x67, 0, 0, 1]));
        assert!(!is_annex_b(&[0, 0]));
        assert!(!is_annex_b(&[]));
    }
}
