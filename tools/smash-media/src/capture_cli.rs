use std::{error::Error, path::PathBuf};

use crate::{
    session::{self, CaptureSize, Input, Session},
    shorts,
};

pub fn run(program: &str, mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    match args.next().as_deref() {
        None | Some("--help" | "-h") => print_help(program),
        Some("backend") if args.next().is_none() => {
            println!(
                "{}",
                if crate::MediaBackend::use_gstreamer(None)? {
                    "gstreamer"
                } else {
                    "ffmpeg"
                }
            );
        }
        Some("devices") => {
            let mut names_only = false;
            let mut backend = None;
            while let Some(flag) = args.next() {
                match flag.as_str() {
                    "--names" => names_only = true,
                    "--backend" => {
                        backend = Some(args.next().ok_or("--backend requires a value")?.parse()?)
                    }
                    _ => {
                        return Err(
                            "Use devices [--names] [--backend auto|ffmpeg|gstreamer]".into()
                        );
                    }
                }
            }
            if crate::MediaBackend::use_gstreamer(backend)? {
                crate::gst::list_devices(names_only)?;
            } else {
                session::list_devices(names_only)?;
            }
        }
        Some("convert") => crate::convert::cli(args.map(Into::into))?,
        Some("interpolate") => crate::interpolate::cli(args.map(Into::into))?,
        Some("short") => {
            let output = args
                .next()
                .ok_or("Use short OUTPUT.mp4 RECORDING.mkv ...")?;
            let sources = args.map(PathBuf::from).collect::<Vec<_>>();
            if crate::MediaBackend::use_gstreamer(None)? {
                crate::gst_shorts::export(&sources, &PathBuf::from(output))?;
            } else {
                shorts::export(&sources, &PathBuf::from(output))?;
            }
        }
        Some(action @ ("record" | "stream" | "preview")) => {
            let mut session = Session {
                preview_only: action == "preview",
                stream: action == "stream",
                ..Session::default()
            };
            let mut input = None;
            let mut audio = None;
            let mut window_audio = false;
            let mut link_port = None;
            let mut link_game_audio = false;
            let mut backend = None;
            while let Some(flag) = args.next() {
                let mut value = || {
                    args.next()
                        .ok_or_else(|| format!("{flag} requires a value"))
                };
                let selected = match flag.as_str() {
                    "--backend" => {
                        backend = Some(value()?.parse()?);
                        None
                    }
                    "--test-pattern" => Some(Input::TestPattern),
                    "--video-device" => Some(Input::DirectShow(value()?, None)),
                    "--window" => {
                        let window = value()?;
                        let (hwnd, pid) = window
                            .split_once(':')
                            .ok_or("Use --window HWND:PID (decimal)")?;
                        let hwnd: u64 = hwnd.parse()?;
                        let pid: u32 = pid.parse()?;
                        if hwnd == 0 || pid == 0 {
                            return Err("Select an active game window".into());
                        }
                        Some(Input::Window {
                            hwnd,
                            pid,
                            audio: false,
                        })
                    }
                    "--window-audio" => {
                        window_audio = true;
                        None
                    }
                    "--input" => Some(Input::File(PathBuf::from(value()?))),
                    "--audio-device" => {
                        audio = Some(value()?);
                        None
                    }
                    "--output-dir" => {
                        session.output_dir = value()?.into();
                        None
                    }
                    "--size" => {
                        let size = value()?;
                        session.size = parse_size(&size)?;
                        None
                    }
                    "--capture-size" => {
                        let size = value()?;
                        session.capture_size = if size == "auto" {
                            CaptureSize::Auto
                        } else {
                            CaptureSize::Fixed(parse_size(&size)?)
                        };
                        None
                    }
                    "--encoder" => {
                        session.encoder = value()?.parse()?;
                        None
                    }
                    "--quality" => {
                        session.quality = value()?.parse()?;
                        None
                    }
                    "--bitrate" => {
                        session.bitrate = value()?.parse()?;
                        None
                    }
                    "--fps" => {
                        session.fps = value()?.parse()?;
                        None
                    }
                    "--seconds" => {
                        session.seconds = Some(value()?.parse()?);
                        None
                    }
                    "--live-link-port" => {
                        link_port = Some(value()?.parse()?);
                        None
                    }
                    "--live-link-game-audio" => {
                        link_game_audio = true;
                        None
                    }
                    "--stream" => {
                        session.stream = true;
                        None
                    }
                    "--highlights" => {
                        session.highlight_seconds = Some(value()?.parse()?);
                        None
                    }
                    "--audio-peaks" => {
                        session.audio_peaks = true;
                        None
                    }
                    "--audio-volume" => {
                        session.audio_volume = value()?.parse()?;
                        None
                    }
                    "--audio-meter" => {
                        session.audio_meter = true;
                        None
                    }
                    "--preview-image" => {
                        session.preview_image = Some(value()?.into());
                        None
                    }
                    "--preview-port" => {
                        session.preview_port = Some(value()?.parse()?);
                        None
                    }
                    "--preview-bgr24" => {
                        session.preview_bgr24 = true;
                        None
                    }
                    "--preview-size" => {
                        session.preview_size = parse_size(&value()?)?;
                        None
                    }
                    "--preview-fps" => {
                        session.preview_fps = value()?.parse()?;
                        None
                    }
                    "--preview-quality" => {
                        session.preview_quality = value()?.parse()?;
                        None
                    }
                    "--overlay" => {
                        session.overlay = Some(value()?.into());
                        None
                    }
                    "--overlay-opacity" => {
                        session.overlay_opacity = value()?.parse()?;
                        None
                    }
                    "--camera-url" | "--camera-file" => {
                        if session.camera.is_some() {
                            return Err("Select only one secondary camera source".into());
                        }
                        let value = value()?;
                        session.camera = Some(if flag == "--camera-url" {
                            session::Camera::Network(value)
                        } else {
                            session::Camera::File(value.into())
                        });
                        None
                    }
                    _ => {
                        return Err(format!("Unknown option {flag}. See {program} --help.").into());
                    }
                };
                if let Some(selected) = selected
                    && input.replace(selected).is_some()
                {
                    return Err("Choose exactly one video input".into());
                }
            }
            session.input = match (input, audio) {
                (Some(Input::Window { hwnd, pid, .. }), None) => Input::Window {
                    hwnd,
                    pid,
                    audio: window_audio,
                },
                (Some(Input::DirectShow(video, _)), audio) if !window_audio => {
                    Input::DirectShow(video, audio)
                }
                (Some(input), None) if !window_audio => input,
                (_, _) if window_audio => return Err(
                    "--window-audio requires --window and cannot be combined with --audio-device"
                        .into(),
                ),
                (None, _) => {
                    return Err(
                        "Choose --window, --video-device, --input, or --test-pattern".into(),
                    );
                }
                _ => return Err("--audio-device requires --video-device".into()),
            };
            if let Some(port) = link_port {
                session.live = Some(crate::live_link::Options::from_env(port, link_game_audio)?);
            } else if link_game_audio {
                return Err("--live-link-game-audio requires --live-link-port".into());
            }
            session.run(backend)?;
        }
        _ => return Err(format!("Unknown command. See {program} --help.").into()),
    }
    Ok(())
}

fn parse_size(value: &str) -> Result<(u16, u16), Box<dyn Error>> {
    let (width, height) = value.split_once('x').ok_or("Use WIDTHxHEIGHT")?;
    Ok((width.parse()?, height.parse()?))
}

pub fn print_help(program: &str) {
    println!(
        "{program}\n\n\
         devices                        List Windows DirectShow inputs\n\
         record --test-pattern          Record a generated picture and tone\n\
         record --window HWND:PID [--window-audio]  Record one Windows game window\n\
         record --video-device NAME     Record a Windows capture device\n\
         record --input FILE            Record a media file at playback speed\n\n\
         stream --video-device NAME     Stream RTMP(S) and record a local MKV\n\
         preview --test-pattern --preview-image PATH   Preview without recording\n\
         convert INPUT OUTPUT [--copy]   Convert a video or audio file\n\
         interpolate INPUT OUTPUT.mp4   Double the frame rate with RIFE AI\n\
         short OUTPUT.mp4 RECORDING.mkv ...   Compile markers and audio highlights\n\
         --live-link-port PORT hosts a read-only link on loopback. FFmpeg only.\n\
         Set STREAM_SMASH_LINK_TOKEN to a fresh 64-digit lowercase hexadecimal key.\n\
         Link audio is off unless --live-link-game-audio uses a separate capture device or the test tone.\n\
         Add --preview-image PATH to record for a live JPEG preview.\n\n\
         While recording, enter mark moment / mark knockout / mark match-end to write a CSV marker.\n\n\
         --preview-port PORT sends fixed-size BGRA frames to a loopback reader.\n\n\
         --preview-bgr24 sends packed BGR24 instead of BGRA on --preview-port.\n\
         --camera-url URL adds a local MJPEG or RTSP inset. --camera-file FILE uses a local video.\n\
         --audio-volume 0-100 adjusts recording audio. --audio-meter prints level updates.\n\n\
         --preview-size WIDTHxHEIGHT, --preview-fps 1-60, --preview-quality 1-100\n\
         --overlay PNG overlays a full-canvas image; --overlay-opacity 0-100\n\n\
         Options: --audio-device NAME, --size WIDTHxHEIGHT, --fps N,\n\
                  --seconds N, --output-dir PATH, --stream, --highlights 10|30|60\n\
         --capture-size WIDTHxHEIGHT|auto (DirectShow only)\n\
         --encoder auto|cpu|amd|nvidia|intel, --quality fast|balanced|detail, --bitrate KBPS\n\
         --backend auto|ffmpeg|gstreamer chooses the recording and streaming backend.\n\
         Set SMASH_MEDIA_RTMP_URL or STREAM_SMASH_RTMP_URL to use RTMP(S).\n\
         With highlights enabled, press h then Enter to save recent footage.\n\
         --audio-peaks also saves highlights when the audio suddenly gets louder.\n\
         Press q then Enter to stop and finalize the recording."
    );
}
