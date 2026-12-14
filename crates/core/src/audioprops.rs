//! Actual audio-file property probing (Stage 3D).
//!
//! Properties come **only from downloaded files** — never from page
//! metadata. The probe is header/metadata-only (no full-file reads into
//! memory beyond what the parser needs), never fails the download, and
//! returns `None` for unsupported/corrupt/truncated/mislabeled files.
//!
//! Extraction strategy:
//! 1. `lofty` (existing dependency): parsed container properties
//!    (sample rate, bit depth when the format exposes it, file type).
//! 2. Manual header fallback for FLAC STREAMINFO, PCM WAV `fmt `, and
//!    MPEG frame headers when lofty cannot parse the (possibly
//!    tag-damaged) file — filling only values lofty didn't provide.
//!
//! Semantics: MP3/other lossy formats report sample rate but **no**
//! invented bit depth. FLAC/WAV report stored values verbatim.

use std::io::Read;
use std::path::Path;

use crate::model::{QualitySource, Track};

/// Properties measured from an actual audio file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioProps {
    pub sample_rate_hz: Option<u32>,
    /// Only when the format explicitly exposes a meaningful bit depth.
    pub bit_depth: Option<u8>,
    /// Container/codec label (e.g. "FLAC", "WAV", "MP3").
    pub format: String,
}

impl AudioProps {
    fn any(&self) -> bool {
        self.sample_rate_hz.is_some() || self.bit_depth.is_some()
    }
}

/// Apply measured properties to a track record. Placeholders are never
/// modified. Page-derived quality is replaced **field-wise**: each
/// property the file reports overwrites its page hint and takes the
/// measured provenance; properties the file doesn't report keep their
/// existing value and provenance (Stage 3D.1 per-property provenance).
pub fn apply_to_track(track: &mut Track, props: &AudioProps, source: QualitySource) {
    if track.is_placeholder || !props.any() {
        return;
    }
    if let Some(sr) = props.sample_rate_hz {
        track.quality.sample_rate_hz = Some(sr);
        track.sample_rate_source = source;
    }
    if let Some(bd) = props.bit_depth {
        track.quality.bit_depth = Some(bd);
        track.bit_depth_source = source;
    }
}

/// Probe an audio file's header/metadata. Returns `None` when neither
/// lofty nor the manual header parsers can establish any property.
pub fn probe_audio_file(path: &Path) -> Option<AudioProps> {
    let mut props = AudioProps {
        sample_rate_hz: None,
        bit_depth: None,
        format: String::new(),
    };
    // WAV format-tag gate (Stage 3D.1): lofty reports fmt
    // bits-per-sample for every WAV encoding, but only PCM /
    // extensible-PCM exposes a meaningful PCM bit depth.
    let head_early = read_head(path, 4096);
    let wav_is_pcm: Option<bool> = head_early
        .as_deref()
        .and_then(|h| parse_wav_fmt(h).map(|(_, _, pcm)| pcm));
    // 1) lofty primary.
    if let Ok(tagged) = lofty::read_from_path(path) {
        use lofty::AudioFile as _;
        use lofty::TaggedFileExt as _;
        let p = tagged.properties();
        props.sample_rate_hz = p.sample_rate();
        props.bit_depth = p.bit_depth();
        props.format = file_type_label(tagged.file_type());
        if wav_is_pcm == Some(false) {
            // Non-PCM WAV (float/compressed): suppress misleading depth.
            props.bit_depth = None;
        }
        if props.any() {
            return Some(props);
        }
    }
    // 2) Manual header fallback (bounded read).
    let head = read_head(path, 64 * 1024)?;
    if let Some((sr, bd)) = parse_flac_streaminfo(&head) {
        props.format = "FLAC".to_string();
        props.sample_rate_hz = props.sample_rate_hz.or(sr);
        props.bit_depth = props.bit_depth.or(bd);
    } else if let Some((sr, bd, _pcm)) = parse_wav_fmt(&head) {
        props.format = "WAV".to_string();
        props.sample_rate_hz = props.sample_rate_hz.or(sr);
        props.bit_depth = props.bit_depth.or(bd);
    } else if let Some(sr) = parse_mp3_frame_rate(&head) {
        props.format = "MP3".to_string();
        props.sample_rate_hz = props.sample_rate_hz.or(Some(sr));
        // Lossy: bit depth intentionally left unknown.
    }
    if props.any() {
        Some(props)
    } else {
        None
    }
}

fn file_type_label(ft: lofty::FileType) -> String {
    // Debug names in lofty 0.18: Flac, Wav, Mpeg, Aiff, Vorbis, Opus,
    // Mp4, Aac, ... Normalize common ones to display labels.
    let raw = format!("{ft:?}");
    match raw.as_str() {
        "Flac" => "FLAC".to_string(),
        "Wav" => "WAV".to_string(),
        "Mpeg" => "MP3".to_string(),
        "Aiff" => "AIFF".to_string(),
        other => other.to_string(),
    }
}

fn read_head(path: &Path, max: usize) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; max];
    let mut len = 0usize;
    loop {
        if len >= max {
            break;
        }
        match f.read(&mut buf[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(_) => return None,
        }
    }
    buf.truncate(len);
    Some(buf)
}

/// FLAC STREAMINFO: sample rate (20 bits), channels-1 (3), bit depth-1 (5).
fn parse_flac_streaminfo(head: &[u8]) -> Option<(Option<u32>, Option<u8>)> {
    if head.len() < 42 || &head[0..4] != b"fLaC" {
        return None;
    }
    // First metadata block must be STREAMINFO (type 0).
    let block_type = head[4] & 0x7F;
    if block_type != 0 {
        return None;
    }
    // STREAMINFO data starts at offset 8: min/max blocksize (4B),
    // min/max framesize (6B), then the packed 64-bit field at offset 18.
    let packed = u64::from_be_bytes(head[18..26].try_into().ok()?);
    let sr = (packed >> 44) as u32;
    let bd_minus1 = ((packed >> 36) & 0x1F) as u32;
    let bd = if bd_minus1 == 31 {
        None // 31 is the reserved/unknown marker in the spec encoding
    } else {
        Some(bd_minus1 as u8 + 1)
    };
    Some((if sr == 0 { None } else { Some(sr) }, bd))
}

/// WAV `fmt ` chunk, format-tag aware (Stage 3D.1).
///
/// Returns `(sample_rate, pcm_bit_depth, is_pcm)`:
/// * tag 1 (PCM): bit depth from bits-per-sample;
/// * tag 0xFFFE (WAVE_FORMAT_EXTENSIBLE): PCM only when the SubFormat
///   GUID is the PCM GUID; bit depth = valid-bits when nonzero, else
///   container bits-per-sample;
/// * any other tag (float, A-law, MP3-in-WAV, ...): `is_pcm=false` and
///   bit depth is **not** reported (sample rate still is).
fn parse_wav_fmt(head: &[u8]) -> Option<(Option<u32>, Option<u8>, bool)> {
    const PCM: u16 = 0x0001;
    const EXTENSIBLE: u16 = 0xFFFE;
    if head.len() < 44 || &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return None;
    }
    let mut off = 12usize;
    while off + 8 <= head.len() {
        let id = &head[off..off + 4];
        let size = u32::from_le_bytes(head[off + 4..off + 8].try_into().ok()?) as usize;
        if id == b"fmt " {
            if size < 16 || off + 8 + 16 > head.len() {
                return None;
            }
            let avail = size.min(head.len() - off - 8);
            let fmt = &head[off + 8..off + 8 + avail];
            let tag = u16::from_le_bytes(fmt[0..2].try_into().ok()?);
            let sr = u32::from_le_bytes(fmt[4..8].try_into().ok()?);
            let sr = if sr == 0 { None } else { Some(sr) };
            let bits = u16::from_le_bytes(fmt[14..16].try_into().ok()?);
            let bd_nonzero = |b: u16| if b == 0 { None } else { Some(b as u8) };
            return match tag {
                PCM => Some((sr, bd_nonzero(bits), true)),
                EXTENSIBLE => {
                    if fmt.len() < 40 {
                        Some((sr, None, false))
                    } else {
                        let valid_bits = u16::from_le_bytes(fmt[18..20].try_into().ok()?);
                        let sub_tag = u16::from_le_bytes(fmt[24..26].try_into().ok()?);
                        if sub_tag == PCM {
                            let bd = if valid_bits > 0 {
                                bd_nonzero(valid_bits)
                            } else {
                                bd_nonzero(bits)
                            };
                            Some((sr, bd, true))
                        } else {
                            Some((sr, None, false))
                        }
                    }
                }
                _ => Some((sr, None, false)),
            };
        }
        off += 8 + size + (size % 2);
    }
    None
}

/// MPEG audio frame header sample rate (first valid frame sync).
fn parse_mp3_frame_rate(head: &[u8]) -> Option<u32> {
    // Skip ID3v2 tag if present.
    let mut start = 0usize;
    if head.len() >= 10 && &head[0..3] == b"ID3" {
        let size = (((head[6] & 0x7F) as usize) << 21)
            | (((head[7] & 0x7F) as usize) << 14)
            | (((head[8] & 0x7F) as usize) << 7)
            | ((head[9] & 0x7F) as usize);
        start = 10 + size;
    }
    let mut i = start;
    while i + 4 <= head.len() {
        let b0 = head[i];
        let b1 = head[i + 1];
        if b0 == 0xFF && (b1 & 0xE0) == 0xE0 {
            let version_bits = (b1 >> 3) & 0x03;
            let layer_bits = (b1 >> 1) & 0x03;
            let sr_index = (head[i + 2] >> 2) & 0x03;
            // layer 01 = Layer III; version 11=MPEG1, 10=MPEG2, 00=MPEG2.5
            let table: &[u32] = match version_bits {
                0b11 => &[44100, 48000, 32000],
                0b10 => &[22050, 24000, 16000],
                0b00 => &[11025, 12000, 8000],
                _ => return None,
            };
            if layer_bits == 0b01 && sr_index < 3 {
                return Some(table[sr_index as usize]);
            }
            return None;
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Track;
    use std::io::Write as _;

    fn write_temp(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.bin");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(bytes).unwrap();
        (dir, path)
    }

    fn wav_bytes(sr: u32, bits: u16) -> Vec<u8> {
        let mut v = Vec::new();
        let data_len = 8u32;
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data_len).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes()); // PCM
        v.extend_from_slice(&2u16.to_le_bytes()); // channels
        v.extend_from_slice(&sr.to_le_bytes());
        v.extend_from_slice(&(sr * 4).to_le_bytes());
        v.extend_from_slice(&4u16.to_le_bytes());
        v.extend_from_slice(&bits.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        v.extend_from_slice(&[0u8; 8]);
        v
    }

    fn wav_tagged(sr: u32, tag: u16, bits: u16, extensible_valid_bits: Option<u16>) -> Vec<u8> {
        // fmt chunk: base 16 bytes (+24 extensible tail when requested).
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&tag.to_le_bytes());
        fmt.extend_from_slice(&2u16.to_le_bytes());
        fmt.extend_from_slice(&sr.to_le_bytes());
        fmt.extend_from_slice(&(sr * 4).to_le_bytes());
        fmt.extend_from_slice(&4u16.to_le_bytes());
        fmt.extend_from_slice(&bits.to_le_bytes());
        if let Some(valid_bits) = extensible_valid_bits {
            fmt.extend_from_slice(&22u16.to_le_bytes()); // cbSize
            fmt.extend_from_slice(&valid_bits.to_le_bytes());
            fmt.extend_from_slice(&0u32.to_le_bytes()); // channel mask
                                                        // SubFormat GUID: KSDATAFORMAT_SUBTYPE_PCI (first u16 = PCM=1)
            fmt.extend_from_slice(&[0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00]);
            fmt.extend_from_slice(&[0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
        }
        let fmt_len = fmt.len() as u32;
        let data_len = 8u32;
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(24 + fmt_len + data_len).to_le_bytes());
        v.extend_from_slice(b"WAVE");
        v.extend_from_slice(b"fmt ");
        v.extend_from_slice(&fmt_len.to_le_bytes());
        v.extend_from_slice(&fmt);
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        v.extend_from_slice(&[0u8; 8]);
        v
    }

    fn flac_crc8(data: &[u8]) -> u8 {
        let mut crc: u8 = 0;
        for &b in data {
            crc ^= b;
            for _ in 0..8 {
                crc = if crc & 0x80 != 0 {
                    (crc << 1) ^ 0x07
                } else {
                    crc << 1
                };
            }
        }
        crc
    }

    fn flac_bytes(sr: u32, bps: u8) -> Vec<u8> {
        let mut streaminfo = Vec::new();
        streaminfo.extend_from_slice(&4096u16.to_be_bytes());
        streaminfo.extend_from_slice(&[0, 0, 0]);
        streaminfo.extend_from_slice(&4096u16.to_be_bytes());
        streaminfo.extend_from_slice(&[0, 0, 0]);
        // total samples = 0 (unknown) in the low 36 bits.
        let packed: u64 = ((sr as u64) << 44)
            | (1u64 << 41) // channels-1 = 1 (stereo)
            | (((bps as u64) - 1) << 36);
        streaminfo.extend_from_slice(&packed.to_be_bytes());
        streaminfo.extend_from_slice(&[0u8; 16]); // MD5 zero (unset)
        assert_eq!(streaminfo.len(), 34);
        let mut v = Vec::new();
        v.extend_from_slice(b"fLaC");
        let mut block = vec![0x80u8]; // last block, type 0 (STREAMINFO)
        block.extend_from_slice(&34u32.to_be_bytes()[1..]);
        block.extend_from_slice(&streaminfo);
        let crc = flac_crc8(&block);
        v.extend_from_slice(&block);
        v.push(crc);
        // Minimal fake frame sync bytes after metadata.
        v.extend_from_slice(&[0xFF, 0xF8, 0x00, 0x00]);
        v
    }

    fn mp3_bytes(sr_index: u8) -> Vec<u8> {
        // MPEG1 Layer III, 128kbps: header FF FB 90 00 at 44100 (index 0).
        let mut v = vec![0xFF, 0xFB, 0x90 | (sr_index << 2), 0x00];
        v.extend_from_slice(&vec![0u8; 413]);
        v.extend_from_slice(&[0xFF, 0xFB, 0x90 | (sr_index << 2), 0x00]);
        v.extend_from_slice(&vec![0u8; 413]);
        v
    }

    #[test]
    fn wav_known_properties() {
        let (_d, p) = write_temp(&wav_bytes(44100, 16));
        let path = p.with_extension("wav");
        std::fs::rename(&p, &path).ok();
        let props = probe_audio_file(&path).expect("wav probed");
        assert_eq!(props.sample_rate_hz, Some(44100));
        assert_eq!(props.bit_depth, Some(16));
        assert_eq!(props.format, "WAV");
        let (_d2, p2) = write_temp(&wav_bytes(48000, 24));
        let path2 = p2.with_extension("wav");
        std::fs::rename(&p2, &path2).ok();
        let props2 = probe_audio_file(&path2).expect("wav24 probed");
        assert_eq!(props2.sample_rate_hz, Some(48000));
        assert_eq!(props2.bit_depth, Some(24));
    }

    #[test]
    fn flac_known_properties() {
        let (_d, p) = write_temp(&flac_bytes(96000, 24));
        let path = p.with_extension("flac");
        std::fs::rename(&p, &path).ok();
        let props = probe_audio_file(&path).expect("flac probed");
        assert_eq!(props.sample_rate_hz, Some(96000));
        assert_eq!(props.bit_depth, Some(24));
        let (_d2, p2) = write_temp(&flac_bytes(44100, 16));
        let path2 = p2.with_extension("flac");
        std::fs::rename(&p2, &path2).ok();
        let props2 = probe_audio_file(&path2).expect("flac16 probed");
        assert_eq!(props2.sample_rate_hz, Some(44100));
        assert_eq!(props2.bit_depth, Some(16));
    }

    #[test]
    fn mp3_sample_rate_without_invented_bit_depth() {
        let (_d, p) = write_temp(&mp3_bytes(0));
        let path = p.with_extension("mp3");
        std::fs::rename(&p, &path).ok();
        let props = probe_audio_file(&path).expect("mp3 probed");
        assert_eq!(props.sample_rate_hz, Some(44100));
        assert_eq!(props.bit_depth, None, "lossy: never invent bit depth");
        let (_d2, p2) = write_temp(&mp3_bytes(1));
        let path2 = p2.with_extension("mp3");
        std::fs::rename(&p2, &path2).ok();
        let props2 = probe_audio_file(&path2).expect("mp3 48k probed");
        assert_eq!(props2.sample_rate_hz, Some(48000));
    }

    #[test]
    fn corrupt_and_unsupported_inputs_yield_none() {
        let (_d, p) = write_temp(b"garbage-data-not-audio");
        assert!(probe_audio_file(&p).is_none());
        let (_d2, p2) = write_temp(&[]);
        assert!(probe_audio_file(&p2).is_none());
        // Truncated WAV (header cut inside fmt chunk).
        let mut trunc = wav_bytes(44100, 16);
        trunc.truncate(20);
        let (_d3, p3) = write_temp(&trunc);
        let path3 = p3.with_extension("wav");
        std::fs::rename(&p3, &path3).ok();
        assert!(probe_audio_file(&path3).is_none());
        // Truncated FLAC (inside STREAMINFO).
        let mut truncf = flac_bytes(44100, 16);
        truncf.truncate(20);
        let (_d4, p4) = write_temp(&truncf);
        let path4 = p4.with_extension("flac");
        std::fs::rename(&p4, &path4).ok();
        assert!(probe_audio_file(&path4).is_none());
    }

    #[test]
    fn apply_to_track_guards_placeholders_and_sets_source() {
        let props = AudioProps {
            sample_rate_hz: Some(48000),
            bit_depth: Some(24),
            format: "FLAC".into(),
        };
        let mut t = Track {
            number: 1,
            ..Default::default()
        };
        apply_to_track(&mut t, &props, QualitySource::DownloadedFile);
        assert_eq!(t.quality.sample_rate_hz, Some(48000));
        assert_eq!(t.quality.bit_depth, Some(24));
        assert_eq!(t.sample_rate_source, QualitySource::DownloadedFile);
        assert_eq!(t.bit_depth_source, QualitySource::DownloadedFile);
        let mut ph = Track {
            number: 2,
            is_placeholder: true,
            ..Default::default()
        };
        apply_to_track(&mut ph, &props, QualitySource::DownloadedFile);
        assert_eq!(ph.quality.sample_rate_hz, None, "placeholder untouched");
        assert_eq!(ph.sample_rate_source, QualitySource::Unknown);
        assert_eq!(ph.bit_depth_source, QualitySource::Unknown);
    }
    #[test]
    fn wav_extensible_pcm_reports_valid_bits() {
        // WAVE_FORMAT_EXTENSIBLE with PCM subformat: container bits 24,
        // valid bits 20 -> report valid bits (20) as the PCM depth.
        let (_d, p) = write_temp(&wav_tagged(48000, 0xFFFE, 24, Some(20)));
        let path = p.with_extension("wav");
        std::fs::rename(&p, &path).ok();
        let props = probe_audio_file(&path).expect("extensible probed");
        assert_eq!(props.sample_rate_hz, Some(48000));
        assert_eq!(props.bit_depth, Some(20));
    }

    #[test]
    fn wav_non_pcm_tags_do_not_report_pcm_bit_depth() {
        // IEEE float (tag 3): sample rate yes, PCM bit depth NO.
        let (_d, p) = write_temp(&wav_tagged(44100, 3, 32, None));
        let path = p.with_extension("wav");
        std::fs::rename(&p, &path).ok();
        let props = probe_audio_file(&path).expect("float wav probed");
        assert_eq!(props.sample_rate_hz, Some(44100));
        assert_eq!(props.bit_depth, None, "float bits are not PCM bit depth");
        // A-law (tag 6): same rule.
        let (_d2, p2) = write_temp(&wav_tagged(8000, 6, 8, None));
        let path2 = p2.with_extension("wav");
        std::fs::rename(&p2, &path2).ok();
        let props2 = probe_audio_file(&path2).expect("alaw probed");
        assert_eq!(props2.sample_rate_hz, Some(8000));
        assert_eq!(props2.bit_depth, None);
    }

    #[test]
    fn apply_to_track_per_property_provenance() {
        // Page hint exists for both; file reports SR only -> SR source
        // becomes DownloadedFile, bit-depth hint+provenance untouched.
        let mut t = Track {
            number: 1,
            quality: crate::model::Quality {
                sample_rate_hz: Some(44100),
                bit_depth: Some(16),
            },
            sample_rate_source: crate::model::QualitySource::Page,
            bit_depth_source: crate::model::QualitySource::Page,
            ..Default::default()
        };
        let props = AudioProps {
            sample_rate_hz: Some(48000),
            bit_depth: None,
            format: "MP3".into(),
        };
        apply_to_track(&mut t, &props, crate::model::QualitySource::PreviewStream);
        assert_eq!(t.quality.sample_rate_hz, Some(48000));
        assert_eq!(
            t.sample_rate_source,
            crate::model::QualitySource::PreviewStream
        );
        assert_eq!(t.quality.bit_depth, Some(16), "page hint preserved");
        assert_eq!(t.bit_depth_source, crate::model::QualitySource::Page);
    }
}
