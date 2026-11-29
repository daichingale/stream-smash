use std::{
    fmt,
    io::{self, Read, Seek, SeekFrom, Write},
};

#[derive(Debug, PartialEq, Eq)]
pub enum WaveFormat {
    Pcm,
    Float,
}

impl fmt::Display for WaveFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Pcm => "PCM",
            Self::Float => "IEEE float",
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct WaveInfo {
    pub format: WaveFormat,
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub frames: u64,
}

impl WaveInfo {
    pub fn duration_seconds(&self) -> f64 {
        self.frames as f64 / f64::from(self.sample_rate)
    }
}

/// Read RIFF/WAVE metadata without allocating or decoding the audio data.
pub fn inspect_wave(mut input: impl Read + Seek) -> io::Result<WaveInfo> {
    Ok(parse(&mut input)?.info)
}

struct Layout {
    info: WaveInfo,
    format_chunk: (u64, u64),
    data_start: u64,
    block_alignment: u64,
}

fn parse(input: &mut (impl Read + Seek)) -> io::Result<Layout> {
    let length = input.seek(SeekFrom::End(0))?;
    input.rewind()?;
    let mut header = [0; 12];
    input.read_exact(&mut header)?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Err(invalid("Expected a little-endian RIFF/WAVE file"));
    }
    let end = 8 + u64::from(le32(&header[4..8]));
    if !(12..=length).contains(&end) {
        return Err(invalid("Invalid RIFF length"));
    }

    let mut format = None;
    let mut data_length = None;
    let mut position = 12;
    while position < end {
        if end - position < 8 {
            return Err(invalid("Incomplete WAVE chunk header"));
        }
        input.seek(SeekFrom::Start(position))?;
        let mut chunk = [0; 8];
        input.read_exact(&mut chunk)?;
        let size = u64::from(le32(&chunk[4..]));
        let payload = position + 8;
        position += 8 + size + size % 2;
        if position > end {
            return Err(invalid("WAVE chunk extends beyond RIFF"));
        }
        match &chunk[..4] {
            b"fmt " if format.is_none() => {
                let (info, alignment) = read_format(input, size)?;
                format = Some((info, alignment, (payload - 8, 8 + size + size % 2)));
            }
            b"data" if data_length.is_none() => data_length = Some((payload, size)),
            b"fmt " | b"data" => return Err(invalid("Duplicate WAVE format or data chunk")),
            _ => {}
        }
    }

    let (mut info, block_alignment, format_chunk) =
        format.ok_or_else(|| invalid("Missing WAVE format"))?;
    let (data_start, data_length) =
        data_length.ok_or_else(|| invalid("Missing WAVE audio data"))?;
    let block_alignment = u64::from(block_alignment);
    if data_length % block_alignment != 0 {
        return Err(invalid("Incomplete WAVE sample frame"));
    }
    info.frames = data_length / block_alignment;
    Ok(Layout {
        info,
        format_chunk,
        data_start,
        block_alignment,
    })
}

/// Copy a half-open sample-frame range while preserving the sample bytes and format.
pub fn trim_wave(
    mut input: impl Read + Seek,
    mut output: impl Write,
    start: u64,
    end: u64,
) -> io::Result<()> {
    let layout = parse(&mut input)?;
    if start >= end || end > layout.info.frames {
        return Err(invalid("Require 0 <= start < end <= total sample frames"));
    }
    let length = (end - start) * layout.block_alignment;
    let fact_size = if layout.info.format == WaveFormat::Float {
        12
    } else {
        0
    };
    let (format_start, format_length) = layout.format_chunk;
    let riff_size = u32::try_from(4 + format_length + fact_size + 8 + length + length % 2)
        .map_err(|_| invalid("Output exceeds RIFF size limits"))?;
    output.write_all(b"RIFF")?;
    output.write_all(&riff_size.to_le_bytes())?;
    output.write_all(b"WAVE")?;
    copy_range(&mut input, &mut output, format_start, format_length)?;
    if fact_size != 0 {
        output.write_all(b"fact\x04\0\0\0")?;
        output.write_all(&((end - start) as u32).to_le_bytes())?;
    }
    output.write_all(b"data")?;
    output.write_all(&(length as u32).to_le_bytes())?;
    copy_range(
        &mut input,
        &mut output,
        layout.data_start + start * layout.block_alignment,
        length,
    )?;
    if !length.is_multiple_of(2) {
        output.write_all(&[0])?;
    }
    Ok(())
}

fn copy_range(
    input: &mut (impl Read + Seek),
    output: &mut impl Write,
    start: u64,
    length: u64,
) -> io::Result<()> {
    input.seek(SeekFrom::Start(start))?;
    if io::copy(&mut input.take(length), output)? != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

fn read_format(input: &mut impl Read, size: u64) -> io::Result<(WaveInfo, u16)> {
    if size < 16 {
        return Err(invalid("Incomplete WAVE format"));
    }
    let mut header = [0; 40];
    input.read_exact(&mut header[..16])?;
    let tag = match le16(&header[..2]) {
        0xfffe if size >= 40 => {
            input.read_exact(&mut header[16..])?;
            let extension_size = le16(&header[16..18]);
            if extension_size < 22
                || u64::from(extension_size) + 18 > size
                || header[26..] != [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]
            {
                return Err(invalid("Unsupported WAVE extensible format"));
            }
            le16(&header[24..26])
        }
        tag => tag,
    };
    let channels = le16(&header[2..4]);
    let sample_rate = le32(&header[4..8]);
    let block_alignment = le16(&header[12..14]);
    let bits_per_sample = le16(&header[14..16]);
    let format = match (tag, bits_per_sample) {
        (1, 8 | 16 | 24 | 32) => WaveFormat::Pcm,
        (3, 32 | 64) => WaveFormat::Float,
        _ => return Err(invalid("Supported WAVE samples are PCM or IEEE float")),
    };
    if channels == 0
        || sample_rate == 0
        || u32::from(block_alignment) != u32::from(channels) * u32::from(bits_per_sample / 8)
    {
        return Err(invalid("Invalid WAVE sample layout"));
    }
    Ok((
        WaveInfo {
            format,
            channels,
            sample_rate,
            bits_per_sample,
            frames: 0,
        },
        block_alignment,
    ))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn le16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn wave() -> Vec<u8> {
        let mut file = b"RIFF\0\0\0\0WAVE".to_vec();
        file.extend_from_slice(b"JUNK\x01\0\0\0X\0");
        file.extend_from_slice(b"fmt \x10\0\0\0\x01\0\x02\0");
        file.extend_from_slice(&48_000_u32.to_le_bytes());
        file.extend_from_slice(&192_000_u32.to_le_bytes());
        file.extend_from_slice(b"\x04\0\x10\0data\x08\0\0\0");
        file.extend_from_slice(&[0; 8]);
        let size = (file.len() - 8) as u32;
        file[4..8].copy_from_slice(&size.to_le_bytes());
        file
    }

    #[test]
    fn skips_padded_chunks_and_counts_sample_frames() {
        let info = inspect_wave(Cursor::new(wave())).unwrap();
        assert_eq!(info.format, WaveFormat::Pcm);
        assert_eq!(info.channels, 2);
        assert_eq!(info.sample_rate, 48_000);
        assert_eq!(info.bits_per_sample, 16);
        assert_eq!(info.frames, 2);
    }

    #[test]
    fn rejects_truncated_wave() {
        let mut file = wave();
        file.pop();
        assert_eq!(
            inspect_wave(Cursor::new(file)).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
