use std::{
    env,
    error::Error,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::{
    convert::write_new,
    gst,
    gst_convert::{discover, file_uri},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const PATTERN: &str = "%08d.png";

pub fn cli(args: impl Iterator<Item = OsString>) -> Result<()> {
    let args = args.collect::<Vec<_>>();
    let [input, output] = args.as_slice() else {
        return Err("Use smash-media interpolate INPUT OUTPUT.mp4".into());
    };
    run(input.as_ref(), output.as_ref())
}

fn run(input: &Path, output: &Path) -> Result<()> {
    if !input.is_file()
        || !output
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
    {
        return Err("Select an existing video file and a new .mp4 output".into());
    }
    let (rife, model) = rife_paths()?;
    let input = file_uri(input)?;
    let tracks = discover(&input)?;
    let (rate, scale) = frame_rate(&tracks)?;
    let has_audio = tracks
        .lines()
        .any(|line| line.trim_start().starts_with("audio #"));
    write_new(output, "mp4", |temporary| {
        let directory = temporary.parent().ok_or("Missing work directory")?;
        let originals = directory.join("source");
        let frames = directory.join("interpolated");
        fs::create_dir(&originals)?;
        fs::create_dir(&frames)?;
        let mut decode = gst::command("gst-launch-1.0");
        decode.args([
            "-q",
            "uridecodebin",
            &format!("uri={input}"),
            "caps=video/x-raw",
            "expose-all-streams=false",
            "!",
            "videorate",
            "!",
            "videoconvert",
            "!",
            &format!("video/x-raw,format=RGB,framerate={rate}/{scale}"),
            "!",
            "pngenc",
            "compression-level=1",
            "!",
            "multifilesink",
            "index=1",
            &location(&originals.join(PATTERN), true)?,
        ]);
        step(&mut decode, "Frame extraction")?;
        let count = fs::read_dir(&originals)?.count();
        if count < 2 || count > i32::MAX as usize / 2 {
            return Err("RIFE needs at least two frames and a supported frame count".into());
        }
        let generated = count * 2;
        let mut ai = Command::new(&rife);
        ai.args(["-i"])
            .arg(&originals)
            .arg("-o")
            .arg(&frames)
            .args(["-n", &generated.to_string(), "-f", PATTERN, "-j", "1:1:1"])
            .arg("-m")
            .arg(&model);
        if let Some(gpu) = env::var_os("SMASH_MEDIA_RIFE_GPU") {
            ai.arg("-g").arg(gpu);
        }
        step(&mut ai, "RIFE AI interpolation")?;
        for index in 1..=generated {
            let path = frames.join(format!("{index:08}.png"));
            if fs::metadata(path).map_or(0, |file| file.len()) == 0 {
                return Err(format!("RIFE did not produce frame {index}").into());
            }
        }
        fs::remove_dir_all(originals)?;
        let fps = rate * 2;
        let mut encode = gst::command("gst-launch-1.0");
        encode.args([
            "-q",
            "mp4mux",
            "name=mux",
            "faststart=true",
            "!",
            "filesink",
            &location(temporary, false)?,
            "multifilesrc",
            "index=1",
            &format!("stop-index={generated}"),
            &location(&frames.join(PATTERN), true)?,
            &format!("caps=image/png,framerate={fps}/{scale}"),
            "!",
            "pngdec",
            "!",
            "videoconvertscale",
            "add-borders=true",
            "!",
            "video/x-raw,format=I420",
            "!",
            "x264enc",
            "speed-preset=veryfast",
            "threads=4",
            "pass=qual",
            "quantizer=19",
            "vbv-buf-capacity=0",
            "!",
            "h264parse",
            "!",
            "queue",
            "!",
            "mux.video_0",
        ]);
        if has_audio {
            encode.args([
                "uridecodebin",
                &format!("uri={input}"),
                "caps=audio/x-raw",
                "expose-all-streams=false",
                "!",
                "queue",
                "!",
                "audioconvert",
                "!",
                "audioresample",
                "!",
                "audio/x-raw,format=S16LE,rate=48000,channels=2",
                "!",
                "voaacenc",
                "bitrate=192000",
                "!",
                "aacparse",
                "!",
                "mux.audio_0",
            ]);
        }
        step(&mut encode, "MP4 encoding")?;
        println!("AI interpolation: {count} to {generated} frames ({fps}/{scale} fps)");
        Ok(())
    })
}

fn frame_rate(report: &str) -> Result<(u32, u32)> {
    let value = report
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("video #"))
        .find_map(|line| {
            line.split_once("framerate=(fraction)")
                .map(|(_, rate)| rate)
        })
        .and_then(|rate| rate.split([',', ' ']).next())
        .or_else(|| {
            report
                .lines()
                .find_map(|line| line.trim().strip_prefix("Frame rate: "))
        })
        .ok_or("Unable to read the source video frame rate")?;
    let (rate, scale) = value
        .trim()
        .split_once('/')
        .ok_or("Invalid source frame rate")?;
    let (rate, scale): (u32, u32) = (rate.parse()?, scale.parse()?);
    if rate == 0 || scale == 0 || rate > i32::MAX as u32 / 2 {
        return Err("The source frame rate cannot be doubled".into());
    }
    Ok((rate, scale))
}

fn location(path: &Path, pattern: bool) -> Result<String> {
    let path = path.to_str().ok_or("GStreamer requires Unicode paths")?;
    let path = if pattern {
        let (directory, _) = path
            .rsplit_once(['/', '\\'])
            .ok_or("Missing frame directory")?;
        format!("{}/{PATTERN}", directory.replace('%', "%%"))
    } else {
        path.to_owned()
    };
    Ok(format!("location={}", path.replace('\\', "\\\\")))
}

fn rife_paths() -> Result<(PathBuf, PathBuf)> {
    let name = if cfg!(windows) {
        "rife-ncnn-vulkan.exe"
    } else {
        "rife-ncnn-vulkan"
    };
    let local = env::current_exe()?.with_file_name(name);
    let executable = env::var_os("SMASH_MEDIA_RIFE")
        .map(PathBuf::from)
        .or_else(|| local.is_file().then_some(local))
        .or_else(|| {
            env::var_os("PATH").and_then(|search| {
                env::split_paths(&search)
                    .map(|dir| dir.join(name))
                    .find(|path| path.is_file())
            })
        })
        .ok_or("Install RIFE ncnn Vulkan and set SMASH_MEDIA_RIFE to its executable path")?;
    let executable = std::path::absolute(executable)?;
    let model = env::var_os("SMASH_MEDIA_RIFE_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| executable.with_file_name("rife-v4.6"));
    if !executable.is_file() {
        return Err("SMASH_MEDIA_RIFE does not point to an executable file".into());
    }
    if !model.is_dir() {
        return Err("Set SMASH_MEDIA_RIFE_MODEL to the RIFE v4.6 model directory".into());
    }
    Ok((executable, model))
}

fn step(command: &mut Command, name: &str) -> Result<()> {
    println!("{name}…");
    let status = command
        .stdin(Stdio::null())
        .status()
        .map_err(|error| format!("{name} could not start: {error}"))?;
    if !status.success() {
        return Err(format!("{name} failed ({status})").into());
    }
    Ok(())
}
