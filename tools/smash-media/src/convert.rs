use std::{
    error::Error,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    process::{self, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::session::ffmpeg;

pub fn trim_wave(input: &Path, output: &Path, start: u64, end: u64) -> Result<(), Box<dyn Error>> {
    if !output
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
    {
        return Err("Use a .wav output file".into());
    }
    write_new(output, "wav", |temporary| {
        crate::wav::trim_wave(File::open(input)?, File::create(temporary)?, start, end)?;
        Ok(())
    })
}

pub fn cli(mut args: impl Iterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let usage = "Use smash-media convert INPUT OUTPUT [--copy] [--backend auto|ffmpeg|gstreamer]";
    let input = PathBuf::from(args.next().ok_or(usage)?);
    let output = PathBuf::from(args.next().ok_or(usage)?);
    let mut copy_streams = false;
    let mut backend = None;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--copy") => copy_streams = true,
            Some("--backend") => {
                backend = Some(
                    args.next()
                        .and_then(|arg| arg.into_string().ok())
                        .ok_or(usage)?
                        .parse()?,
                )
            }
            _ => return Err(usage.into()),
        }
    }
    run(&input, &output, copy_streams, backend)
}

pub fn run(
    input: &Path,
    output: &Path,
    copy_streams: bool,
    backend: Option<crate::MediaBackend>,
) -> Result<(), Box<dyn Error>> {
    if output
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("avi"))
        && (input == Path::new("-")
            || input
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("y4m")))
    {
        return write_new(output, "avi", |temporary| {
            let file = File::create(temporary)?;
            if input == Path::new("-") {
                crate::avi::mux(io::stdin().lock(), file)
            } else {
                crate::avi::mux(File::open(input)?, file)
            }
        });
    }
    let input = std::path::absolute(input)?;
    if !input.is_file() {
        return Err("Conversion requires a local input file".into());
    }
    let output = std::path::absolute(output)?;
    if output.symlink_metadata().is_ok() {
        return Err("Select a new output file. Existing files are preserved.".into());
    }
    let extension = output
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or("Use an MP4, MKV, WebM, M4A, WAV, MP3, FLAC, or Ogg output file")?
        .to_ascii_lowercase();
    if crate::MediaBackend::use_gstreamer(backend)? {
        return write_new(&output, &extension, |temporary| {
            crate::gst_convert::run(&input, temporary, copy_streams)
        });
    }
    let (container, video, audio): (_, &[&str], &[&str]) = match extension.as_str() {
        "mp4" => ("mp4", &["libx264", "veryfast"], &["aac", "160k"]),
        "mkv" => ("matroska", &["libx264", "veryfast"], &["aac", "160k"]),
        "webm" => ("webm", &["libvpx-vp9", "realtime"], &["libopus", "128k"]),
        "m4a" => ("ipod", &[], &["aac", "160k"]),
        "wav" => ("wav", &[], &["pcm_s16le"]),
        "mp3" => ("mp3", &[], &["libmp3lame", "192k"]),
        "flac" => ("flac", &[], &["flac"]),
        "ogg" | "oga" => ("ogg", &[], &["libvorbis", "160k"]),
        _ => return Err("Use an MP4, MKV, WebM, M4A, WAV, MP3, FLAC, or Ogg output file".into()),
    };
    let mut command = ffmpeg();
    command
        .args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "warning",
            "-n",
            "-i",
        ])
        .arg(input);
    match video {
        [] if copy_streams => return Err("--copy requires an MP4, MKV, or WebM output".into()),
        [] => {
            command.args(["-map", "0:a:0"]);
        }
        _ => {
            command.args(["-map", "0:V:0", "-map", "0:a:0?"]);
        }
    }
    if copy_streams {
        command.args(["-c", "copy"]);
    } else {
        if let [encoder, preset] = video {
            command.args(["-c:v", encoder, "-pix_fmt", "yuv420p", "-threads:v", "4"]);
            if container == "webm" {
                command.args([
                    "-deadline",
                    preset,
                    "-cpu-used",
                    "4",
                    "-crf",
                    "32",
                    "-b:v",
                    "0",
                ]);
            } else {
                // Pad odd input dimensions without stretching the picture.
                command.args([
                    "-vf",
                    "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                    "-preset",
                    preset,
                    "-crf",
                    "20",
                ]);
            }
        }
        command.args(["-c:a", audio[0]]);
        if let [_, bitrate] = audio {
            command.args(["-b:a", bitrate]);
        }
    }
    if matches!(container, "mp4" | "ipod") {
        command.args(["-movflags", "+faststart"]);
    }
    write_new(&output, &extension, |temporary| {
        let status = command
            .args(["-f", container])
            .arg(temporary)
            .stdin(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(format!("Conversion failed ({status})").into());
        }
        Ok(())
    })
}

pub(crate) fn write_new(
    output: &Path,
    extension: &str,
    write: impl FnOnce(&Path) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    let output = std::path::absolute(output)?;
    if output.symlink_metadata().is_ok() {
        return Err("Select a new output file. Existing files are preserved.".into());
    }
    let parent = output.parent().ok_or("Select an output file")?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let scratch = parent.join(format!(".smash-media-{}-{stamp}", process::id()));
    fs::create_dir(&scratch)?;
    let scratch = Scratch(scratch);
    let temporary = scratch.0.join("output").with_extension(extension);
    write(&temporary)?;
    publish(&temporary, &output)?;
    println!("Converted: {}", output.display());
    Ok(())
}

fn publish(temporary: &Path, output: &Path) -> io::Result<()> {
    match fs::hard_link(temporary, output) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(error),
        Err(_) => {
            // Filesystems such as exFAT may not support hard links.
            let mut input = File::open(temporary)?;
            let mut destination = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)?;
            let result =
                io::copy(&mut input, &mut destination).and_then(|_| destination.sync_all());
            drop(destination);
            if result.is_err() {
                let _ = fs::remove_file(output);
            }
            result
        }
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
