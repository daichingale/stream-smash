use std::{error::Error, fmt::Write, path::Path, process::Stdio};

use crate::gst;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const H264: &[&str] = &[
    "videoconvert",
    "!",
    "video/x-raw,format=I420",
    "!",
    "x264enc",
    "speed-preset=veryfast",
    "pass=qual",
    "quantizer=20",
    "vbv-buf-capacity=0",
    "threads=4",
    "rc-lookahead=6",
    "!",
    "h264parse",
];
const VP9: &[&str] = &[
    "videoconvert",
    "!",
    "video/x-raw,format=I420",
    "!",
    "vp9enc",
    "deadline=1",
    "cpu-used=4",
    "cq-level=32",
    "end-usage=cq",
    "threads=4",
];
const AAC: &[&str] = &[
    "audioconvert",
    "!",
    "audioresample",
    "!",
    "audio/x-raw,format=S16LE,rate=48000,channels=2",
    "!",
    "voaacenc",
    "bitrate=160000",
    "!",
    "aacparse",
];
const OPUS: &[&str] = &[
    "audioconvert",
    "!",
    "audioresample",
    "!",
    "audio/x-raw,rate=48000,channels=2",
    "!",
    "opusenc",
    "bitrate=128000",
];

#[derive(Default)]
struct Tracks<'a> {
    video: Option<&'a str>,
    audio: Option<&'a str>,
}

impl<'a> Tracks<'a> {
    fn parse(discovery: &'a str) -> Self {
        let mut tracks = Self::default();
        for line in discovery.lines() {
            let Some((description, caps)) = line.trim_start().split_once(':') else {
                continue;
            };
            let caps = caps.trim();
            if (description.starts_with("video #") || description == "video")
                && caps.starts_with("video/")
            {
                tracks.video.get_or_insert(caps);
            } else if (description.starts_with("audio #") || description == "audio")
                && caps.starts_with("audio/")
            {
                tracks.audio.get_or_insert(caps);
            }
        }
        tracks
    }
}

pub(crate) fn run(input: &Path, output: &Path, copy_streams: bool) -> Result<()> {
    let extension = output
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    let (mux, video_encoder, audio_encoder): (Option<&str>, &[&str], &[&str]) = match extension {
        "mp4" => (Some("mp4mux"), H264, AAC),
        "mkv" => (Some("matroskamux"), H264, AAC),
        "webm" => (Some("webmmux"), VP9, OPUS),
        "m4a" => (Some("mp4mux"), &[], AAC),
        "wav" => (
            None,
            &[],
            &[
                "audioconvert",
                "!",
                "audioresample",
                "!",
                "audio/x-raw,format=S16LE",
                "!",
                "wavenc",
            ],
        ),
        "mp3" => (
            None,
            &[],
            &[
                "audioconvert",
                "!",
                "audioresample",
                "!",
                "audio/x-raw,rate=48000,channels=2",
                "!",
                "lamemp3enc",
                "target=bitrate",
                "bitrate=192",
                "cbr=true",
                "!",
                "mpegaudioparse",
            ],
        ),
        "flac" => (None, &[], &["audioconvert", "!", "flacenc", "quality=5"]),
        "ogg" | "oga" => (
            None,
            &[],
            &[
                "audioconvert",
                "!",
                "audioresample",
                "!",
                "vorbisenc",
                "quality=0.5",
                "!",
                "oggmux",
            ],
        ),
        _ => return Err("Use an MP4, MKV, WebM, M4A, WAV, MP3, FLAC, or Ogg output file".into()),
    };
    let audio_only = video_encoder.is_empty();
    if audio_only && copy_streams {
        return Err("--copy requires an MP4, MKV, or WebM output".into());
    }
    let uri = file_uri(input)?;
    let report = discover(&uri)?;
    let tracks = Tracks::parse(&report);
    let missing_required_decoder = !copy_streams
        && report.lines().any(|line| line.trim() == "Missing plugins")
        && (report.contains("decoder-audio/") || !audio_only && report.contains("decoder-video/"));
    if tracks.video.is_none() && tracks.audio.is_none() || missing_required_decoder {
        return Err(format!(
            "GStreamer could not identify input tracks: {}",
            report.trim()
        )
        .into());
    }
    if audio_only && tracks.audio.is_none() {
        return Err("No audio track found in input".into());
    }
    if !audio_only && tracks.video.is_none() {
        return Err("No video track found in input".into());
    }

    let mut settings = gst::command("gst-launch-1.0");
    settings
        .args(["-q", "uridecodebin3"])
        .arg(format!("uri={uri}"));
    let input_video = tracks.video.map(caps_name);
    let input_audio = tracks.audio.map(caps_name);
    if copy_streams {
        let mut caps = input_video.unwrap_or_default().to_string();
        if let Some(audio) = input_audio {
            caps.push(';');
            caps.push_str(audio);
            if audio == "audio/mpeg" {
                caps.push_str(",mpegversion=4");
            }
        }
        settings.arg(format!("caps={caps}"));
    } else if audio_only && let Some(video) = input_video {
        // Let the unused video pass through compressed instead of decoding it.
        settings.arg(format!("caps=audio/x-raw(ANY);{video}"));
    }
    let location = format!(
        "location={}",
        output
            .to_str()
            .ok_or("Output path must be Unicode")?
            .replace('\\', "\\\\")
    );
    settings.args(["name=source"]);
    if let Some(mux) = mux {
        settings.args([mux, "name=mux"]);
        if mux == "mp4mux" {
            settings.arg("faststart=true");
        }
        settings.args(["!", "filesink", &location]);
    }
    if let Some(video) = input_video {
        settings.args([
            "source.video_0",
            "!",
            "queue",
            "max-size-bytes=67108864",
            "max-size-time=0",
            "max-size-buffers=0",
            "!",
        ]);
        if audio_only {
            settings.args(["fakesink", "async=false"]);
        } else if copy_streams {
            let parser = copy_video_parser(extension, video)?;
            settings.args([parser, "!", "queue", "!", "mux.video_0"]);
        } else {
            settings
                .args(video_encoder)
                .args(["!", "queue", "!", "mux.video_0"]);
        }
    }
    if let Some(audio) = input_audio {
        settings.args(["source.audio_0", "!", "queue", "!"]);
        if copy_streams {
            let parser = copy_audio_parser(extension, audio, tracks.audio.unwrap_or_default())?;
            settings.args([parser, "!", "queue", "!", "mux.audio_0"]);
        } else {
            settings.args(audio_encoder);
            if mux.is_some() {
                settings.args(["!", "queue", "!", "mux.audio_0"]);
            } else {
                settings.args(["!", "filesink", &location]);
            }
        }
    }
    let status = settings
        .stdin(Stdio::null())
        .status()
        .map_err(|error| format!("Could not start GStreamer conversion: {error}"))?;
    if !status.success() {
        return Err(format!("GStreamer conversion failed ({status})").into());
    }
    Ok(())
}

fn caps_name(caps: &str) -> &str {
    caps.split(',').next().unwrap_or(caps)
}

fn copy_video_parser(extension: &str, caps: &str) -> Result<&'static str> {
    match (extension, caps) {
        ("mp4" | "mkv", "video/x-h264") => Ok("h264parse"),
        ("mp4" | "mkv", "video/x-h265") => Ok("h265parse"),
        ("mkv" | "webm", "video/x-vp8") => Ok("identity"),
        ("mkv" | "webm", "video/x-vp9") => Ok("vp9parse"),
        _ => {
            Err(format!("Cannot copy {caps} into {extension}. Remove --copy to encode it.").into())
        }
    }
}

fn copy_audio_parser(extension: &str, caps: &str, full_caps: &str) -> Result<&'static str> {
    match (extension, caps) {
        ("mp4" | "mkv", "audio/mpeg") if full_caps.contains("mpegversion=(int)4") => Ok("aacparse"),
        ("mkv" | "webm", "audio/x-opus") => Ok("opusparse"),
        ("mkv" | "webm", "audio/x-vorbis") => Ok("vorbisparse"),
        _ => {
            Err(format!("Cannot copy {caps} into {extension}. Remove --copy to encode it.").into())
        }
    }
}

pub(crate) fn discover(uri: &str) -> Result<String> {
    let discovery = gst::command("gst-discoverer-1.0")
        .env("LC_ALL", "C")
        .args(["-v", uri])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not start GStreamer media discovery: {error}"))?;
    if !discovery.status.success() {
        return Err(format!(
            "GStreamer could not inspect {uri}: {}",
            String::from_utf8_lossy(&discovery.stderr)
        )
        .into());
    }
    Ok(String::from_utf8_lossy(&discovery.stdout).into_owned())
}

pub(crate) fn file_uri(path: &Path) -> Result<String> {
    let absolute = std::path::absolute(path)?;
    let path = absolute.to_str().ok_or("Input path must be Unicode")?;
    #[cfg(windows)]
    let path = {
        let path = path.replace('\\', "/");
        if let Some(unc) = path.strip_prefix("//?/UNC/") {
            format!("//{unc}")
        } else {
            path.strip_prefix("//?/").unwrap_or(&path).to_string()
        }
    };
    let mut uri = if cfg!(windows) && path.starts_with("//") {
        String::from("file:")
    } else if path.starts_with('/') {
        String::from("file://")
    } else {
        String::from("file:///")
    };
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
            uri.push(char::from(byte));
        } else {
            write!(uri, "%{byte:02X}")?;
        }
    }
    Ok(uri)
}
