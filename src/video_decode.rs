//! H.264 decoding for the embedded device mirror.
//!
//! scrcpy sends Annex-B H.264 access units. openh264 decodes them to YUV,
//! which is converted to RGBA for an egui texture. The decoder is stateful:
//! config packets (SPS/PPS) must be fed before the delta frames that need them.

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;

/// One decoded frame, ready for texture upload.
pub struct VideoFrame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

pub struct VideoDecoder {
    decoder: Decoder,
}

impl VideoDecoder {
    pub fn new() -> Result<Self, String> {
        let decoder =
            Decoder::new().map_err(|e| format!("could not start H.264 decoder: {e}"))?;
        Ok(Self { decoder })
    }

    /// Decode one Annex-B access unit. `None` means the decoder buffered the
    /// packet and produced no frame yet.
    pub fn decode(&mut self, data: &[u8]) -> Result<Option<VideoFrame>, String> {
        let Some(yuv) = self
            .decoder
            .decode(data)
            .map_err(|e| format!("H.264 decode failed: {e}"))?
        else {
            return Ok(None);
        };
        let (width, height) = yuv.dimensions();
        let mut rgba = vec![0u8; width * height * 4];
        yuv.write_rgba8(&mut rgba);
        Ok(Some(VideoFrame {
            width,
            height,
            rgba,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openh264::encoder::Encoder;
    use openh264::formats::YUVBuffer;

    #[test]
    fn encodes_then_decodes_a_frame() {
        let yuv = YUVBuffer::new(64, 48);
        let mut encoder = Encoder::new().unwrap();
        let data = encoder.encode(&yuv).unwrap().to_vec();

        let mut decoder = VideoDecoder::new().unwrap();
        let frame = decoder
            .decode(&data)
            .unwrap()
            .expect("first IDR frame should decode");
        assert_eq!((frame.width, frame.height), (64, 48));
        assert_eq!(frame.rgba.len(), 64 * 48 * 4);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        let mut decoder = VideoDecoder::new().unwrap();
        match decoder.decode(&[0x00, 0x00, 0x00, 0x01, 0x67, 0x00]) {
            Ok(None) | Err(_) => {}
            Ok(Some(_)) => panic!("decoded garbage into a frame"),
        }
    }
}
