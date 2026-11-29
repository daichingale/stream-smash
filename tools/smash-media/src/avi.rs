use std::{
    error::Error,
    io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Format {
    width: u32,
    height: u32,
    rate: u32,
    scale: u32,
    frame_bytes: u32,
}

pub fn mux(input: impl Read, output: impl Write + Seek) -> Result<()> {
    let mut input = BufReader::new(input);
    let mut output = BufWriter::new(output);
    let mut line = Vec::new();
    if !read_line(&mut input, &mut line)? {
        return Err("Missing YUV4MPEG2 header".into());
    }
    let format = parse_format(std::str::from_utf8(&line)?)?;
    let (total_frames, stream_length) = header(&mut output, &format)?;
    let movi_header = output.stream_position()?;
    let mut frame = vec![0; format.frame_bytes as usize];
    output.write_all(b"LIST\0\0\0\0movi")?;
    let frame_chunk = u64::from(format.frame_bytes) + 8;
    let mut count = 0_u32;
    while read_line(&mut input, &mut line)? {
        if line != b"FRAME\n" {
            return Err("Expected progressive YUV4MPEG2 FRAME without per-frame tags".into());
        }
        let next_count = u64::from(count) + 1;
        let final_size = movi_header + 12 + 8 + next_count * (frame_chunk + 16);
        if final_size - 8 > u64::from(u32::MAX) {
            return Err("Output exceeds the 4 GiB RIFF AVI limit".into());
        }
        input.read_exact(&mut frame)?;
        output.write_all(b"00dc")?;
        integers(&mut output, &[format.frame_bytes])?;
        output.write_all(&frame)?;
        count += 1;
    }
    if count == 0 {
        return Err("Input contains no video frames".into());
    }
    let index_start = output.stream_position()?;
    output.write_all(b"idx1")?;
    integers(&mut output, &[count * 16])?;
    for i in 0..u64::from(count) {
        output.write_all(b"00dc")?;
        integers(
            &mut output,
            &[0x10, (4 + i * frame_chunk) as u32, format.frame_bytes],
        )?;
    }
    let end = output.stream_position()?;
    for (position, value) in [
        (4, (end - 8) as u32),
        (total_frames, count),
        (stream_length, count),
        (movi_header + 4, (index_start - movi_header - 8) as u32),
    ] {
        output.seek(SeekFrom::Start(position))?;
        integers(&mut output, &[value])?;
    }
    output.flush()?;
    Ok(())
}

fn read_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> Result<bool> {
    line.clear();
    if input.take(4096).read_until(b'\n', line)? == 0 {
        return Ok(false);
    }
    if line.last() != Some(&b'\n') {
        return Err("Incomplete or oversized YUV4MPEG2 header".into());
    }
    Ok(true)
}

fn parse_format(header: &str) -> Result<Format> {
    let mut fields = header.split_ascii_whitespace();
    if fields.next() != Some("YUV4MPEG2") {
        return Err("Input is not YUV4MPEG2".into());
    }
    let (mut width, mut height, mut rate, mut scale) = (0_u32, 0_u32, 0_u32, 0_u32);
    for field in fields {
        let (tag, value) = field.split_at_checked(1).ok_or("Invalid YUV4MPEG2 field")?;
        match tag {
            "W" => width = value.parse()?,
            "H" => height = value.parse()?,
            "F" => {
                let (num, den) = value
                    .split_once(':')
                    .ok_or("Missing frame rate denominator")?;
                rate = num.parse()?;
                scale = den.parse()?;
            }
            "I" if value == "p" => {}
            "A" if matches!(value, "0:0" | "1:1") => {}
            "C" if matches!(value, "420" | "420jpeg") => {}
            "X" if value != "COLORRANGE=FULL" => {}
            _ => return Err(format!("Unsupported YUV4MPEG2 field: {field}").into()),
        }
    }
    if !(2..=3840).contains(&width)
        || !(2..=2160).contains(&height)
        || width % 2 != 0
        || height % 2 != 0
        || rate == 0
        || scale == 0
        || u64::from(rate) > 240 * u64::from(scale)
        || u64::from(rate) * 100 < u64::from(scale)
    {
        return Err("Use even dimensions up to 3840x2160 and 0.01–240 fps".into());
    }
    Ok(Format {
        width,
        height,
        rate,
        scale,
        frame_bytes: width * height * 3 / 2,
    })
}

fn header(output: &mut (impl Write + Seek), format: &Format) -> Result<(u64, u64)> {
    let Format {
        width,
        height,
        rate,
        scale,
        frame_bytes,
    } = *format;
    let micros = (1_000_000 * u64::from(scale) / u64::from(rate)) as u32;
    let bytes_per_second =
        (u64::from(frame_bytes + 8) * u64::from(rate)).div_ceil(u64::from(scale)) as u32;
    output.write_all(b"RIFF\0\0\0\0AVI LIST")?;
    integers(output, &[192])?;
    output.write_all(b"hdrlavih")?;
    integers(output, &[56, micros, bytes_per_second, 0, 0x10])?;
    let total_frames = output.stream_position()?;
    integers(output, &[0, 0, 1, frame_bytes, width, height, 0, 0, 0, 0])?;
    output.write_all(b"LIST")?;
    integers(output, &[116])?;
    output.write_all(b"strlstrh")?;
    integers(output, &[56])?;
    output.write_all(b"vidsI420")?;
    integers(output, &[0, 0, 0, scale, rate, 0])?;
    let stream_length = output.stream_position()?;
    integers(output, &[0, frame_bytes, u32::MAX, 0, 0])?;
    output.write_all(&(width as u16).to_le_bytes())?;
    output.write_all(&(height as u16).to_le_bytes())?;
    output.write_all(b"strf")?;
    integers(output, &[40, 40, width, height, (12 << 16) | 1])?;
    output.write_all(b"I420")?;
    integers(output, &[frame_bytes, 0, 0, 0, 0])?;
    Ok((total_frames, stream_length))
}

fn integers(output: &mut impl Write, values: &[u32]) -> std::io::Result<()> {
    for value in values {
        output.write_all(&value.to_le_bytes())?;
    }
    Ok(())
}
