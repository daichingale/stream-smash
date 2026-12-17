use std::{
    env,
    error::Error,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    process::{self, Child, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    gst,
    gst_highlight::Replay,
    highlight::{AudioPeaks, Request},
    markers::{Marker, MarkerSheet},
    session::{Camera, CaptureSize, Input, Session, camera_protocol},
    stream,
    video::{Encoder, Quality},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub(crate) fn run(session: Session) -> Result<()> {
    let preview = Preview::for_session(&session)?;
    if session.preview_only && (preview.is_none() || session.stream) {
        return Err("Preview requires an output and cannot stream".into());
    }
    if session.preview_only && session.highlight_seconds.is_some() {
        return Err("Preview does not accept replay highlights".into());
    }
    let destination = if session.stream {
        let url = env::var("STREAM_SMASH_RTMP_URL")
            .or_else(|_| env::var("SMASH_MEDIA_RTMP_URL"))
            .map_err(|_| "Set SMASH_MEDIA_RTMP_URL or STREAM_SMASH_RTMP_URL before streaming")?;
        stream::validate_url(&url)?;
        Some(url)
    } else {
        None
    };
    let relay_port = if destination.is_some() {
        Some(
            UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?
                .local_addr()?
                .port(),
        )
    } else {
        None
    };
    let path = if session.preview_only {
        None
    } else {
        fs::create_dir_all(&session.output_dir)?;
        let millis = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        Some(
            std::path::absolute(&session.output_dir)?
                .join(format!("StreamSmash-{millis}-{}.mkv", process::id())),
        )
    };
    let mut command = gst::command("gst-launch-1.0");
    command.args(["-q", "-e"]).stdin(Stdio::null());
    if matches!(&session.camera, Some(Camera::Network(url)) if camera_protocol(url)? == "http") {
        // Camera addresses are local IPv4 literals; keep discovery and traffic on the LAN.
        command
            .env("GIO_USE_PROXY_RESOLVER", "dummy")
            .env_remove("http_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("all_proxy")
            .env_remove("ALL_PROXY");
    }
    let mut graph = Pipeline::default();
    let (audio, timed_source) = graph.sources(&session)?;
    graph.preprocess(&session)?;
    if let Some(preview) = &preview {
        graph.preview(&session, preview);
        command.stdout(Stdio::piped());
    } else {
        command.stdout(Stdio::null());
    }
    let encoder = if let Some(path) = &path {
        let encoder = graph.record(&session, path, audio, relay_port)?;
        Some(encoder)
    } else {
        None
    };
    let replay = match (&path, session.highlight_seconds) {
        (Some(path), Some(seconds)) => Some(Replay::new(path, seconds)?),
        _ => None,
    };
    if let Some(replay) = &replay {
        graph.0.extend(replay.pipeline_args(audio)?);
    }
    if path.is_some() {
        command
            .env(
                "GST_DEBUG",
                if session.audio_meter || session.audio_peaks {
                    "identity:7,level:6"
                } else {
                    "identity:7"
                },
            )
            .env("GST_DEBUG_NO_COLOR", "1")
            .env_remove("GST_DEBUG_FILE")
            .stderr(Stdio::piped());
    }
    command.args(graph.0);
    let clock = Arc::new(AtomicU64::new(u64::MAX));
    let marker_clock = Arc::clone(&clock);
    let mut markers = path.clone().map(MarkerSheet::new);
    let (request_stop, stop) = mpsc::channel();
    let (replay_requests, replay_queue) = mpsc::sync_channel(4);
    let manual_replay = replay.as_ref().map(|_| replay_requests.clone());
    thread::spawn(move || {
        for line in io::stdin()
            .lock()
            .lines()
            .map_while(std::result::Result::ok)
        {
            let command = line.trim();
            if command == "q" {
                let _ = request_stop.send(());
                break;
            }
            if command == "h" {
                match &manual_replay {
                    Some(sender) if sender.try_send(Request::Manual).is_ok() => {}
                    Some(_) => eprintln!("Highlight unavailable: request queue is full."),
                    None => eprintln!("Highlight unavailable: start recording with --highlights."),
                }
            }
            if let Some(marker) = Marker::from_command(command)
                && let Some(sheet) = &mut markers
            {
                let time = marker_clock.load(Ordering::Relaxed);
                if time == u64::MAX {
                    eprintln!("Marker unavailable: recording has no media timestamp yet.");
                } else if let Err(error) = sheet.add(marker, time) {
                    eprintln!("Marker unavailable: {error}");
                }
            }
        }
    });
    let done = AtomicBool::new(false);
    let result = thread::scope(|scope| -> Result<()> {
        if let (Some(port), Some(url)) = (relay_port, destination.as_deref()) {
            let done = &done;
            scope.spawn(move || relay(port, url, audio, done));
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                done.store(true, Ordering::Relaxed);
                return Err(format!("Could not launch GStreamer capture: {error}").into());
            }
        };
        if let Some(stderr) = child.stderr.take() {
            let clock = &clock;
            let audio_trigger = session.audio_peaks.then_some(replay_requests);
            scope.spawn(move || update_clock(stderr, clock, session.audio_meter, audio_trigger));
        }
        if let Some(replay) = &replay {
            let done = &done;
            scope.spawn(move || replay.run_requests(replay_queue, audio, done));
        }
        if let (Some(preview), Some(stdout)) = (preview, child.stdout.take()) {
            scope.spawn(move || preview.forward(stdout));
        }
        if let Some(path) = &path {
            println!("Recording: {}", path.display());
        }
        if let Some(encoder) = encoder {
            let (width, height) = session.size;
            println!(
                "Encoder: {encoder} | {width}x{height} {} fps | {} kbps target",
                session.fps, session.bitrate
            );
        }
        if destination.is_some() {
            println!("RTMP output enabled. Check the receiving service for live status.");
        }
        let time_limit = if timed_source && session.camera.is_none() {
            None
        } else {
            session.seconds.map(Duration::from_secs)
        };
        let result = wait_capture(&mut child, &stop, time_limit);
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Let the relay drain queued datagrams after a normally completed finite recording.
        if relay_port.is_some() && matches!(&result, Ok((status, false)) if status.success()) {
            thread::sleep(Duration::from_millis(400));
        }
        done.store(true, Ordering::Relaxed);
        let (status, requested) = result?;
        if !status.success() && !requested {
            return Err(format!("GStreamer capture failed ({status})").into());
        }
        if let Some(path) = &path {
            if fs::metadata(path).map_or(0, |metadata| metadata.len()) == 0 {
                return Err("GStreamer capture produced no usable recording".into());
            }
            println!("Saved: {}", path.display());
        }
        Ok(())
    });
    if result.is_err()
        && let Some(path) = &path
        && fs::metadata(path).map_or(0, |metadata| metadata.len()) == 0
    {
        let _ = fs::remove_file(path);
    }
    result
}

fn update_clock(
    input: impl Read,
    clock: &AtomicU64,
    audio_meter: bool,
    audio_trigger: Option<mpsc::SyncSender<Request>>,
) {
    let mut origin = None;
    let mut displayed = None;
    let mut first_channel = None;
    let mut audio_samples = 0_u64;
    let mut peaks = AudioPeaks::default();
    let mut pending_peak = None;
    for line in BufReader::new(input)
        .lines()
        .map_while(std::result::Result::ok)
    {
        if line.contains("<smash-clock>") {
            if let Some(time) = line
                .split_once("pts: ")
                .and_then(|(_, value)| value.split_once(','))
                .and_then(|(time, _)| parse_time(time))
            {
                let origin = *origin.get_or_insert(time);
                let elapsed = time.saturating_sub(origin);
                clock.store(elapsed, Ordering::Relaxed);
                let seconds = elapsed / 1_000_000;
                if displayed != Some(seconds) {
                    displayed = Some(seconds);
                    println!(
                        "Media time: {:02}:{:02}:{:02}",
                        seconds / 3600,
                        seconds / 60 % 60,
                        seconds % 60
                    );
                }
            }
        } else if line.contains("<smash-level>") {
            if let Some(level) = line
                .split_once("message: RMS ")
                .and_then(|(_, value)| value.split_once(" dB"))
                .and_then(|(level, _)| level.parse::<f64>().ok())
                && let Some(first) = first_channel.replace(level)
            {
                first_channel = None;
                audio_samples += 1;
                let level = first.max(level).clamp(-60.0, 0.0);
                if audio_meter && audio_samples.is_multiple_of(3) {
                    println!("Audio level: {level:.1}");
                }
                if let Some(trigger) = &audio_trigger {
                    if peaks.update(level) {
                        // Let the two-second replay segment containing the rise close.
                        pending_peak = Some(audio_samples + 24);
                    }
                    if pending_peak.is_some_and(|due| audio_samples >= due) {
                        pending_peak = None;
                        let _ = trigger.try_send(Request::AudioPeak);
                    }
                }
            }
        } else {
            eprintln!("{line}");
        }
    }
}

fn parse_time(value: &str) -> Option<u64> {
    let (hours, rest) = value.split_once(':')?;
    let (minutes, rest) = rest.split_once(':')?;
    let (seconds, nanos) = rest.split_once('.')?;
    if nanos.len() != 9 {
        return None;
    }
    let seconds = hours
        .parse::<u64>()
        .ok()?
        .checked_mul(3600)?
        .checked_add(minutes.parse::<u64>().ok()?.checked_mul(60)?)?
        .checked_add(seconds.parse().ok()?)?;
    seconds
        .checked_mul(1_000_000)?
        .checked_add(nanos.parse::<u64>().ok()? / 1000)
}

fn wait_capture(
    child: &mut Child,
    stop: &mpsc::Receiver<()>,
    limit: Option<Duration>,
) -> io::Result<(ExitStatus, bool)> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((status, false));
        }
        if stop.try_recv().is_ok() || limit.is_some_and(|limit| start.elapsed() >= limit) {
            // gst-launch handles SIGINT and sends EOS before exiting; Windows uses a streamable
            // recording instead so the already-written frames survive terminating the process.
            #[cfg(unix)]
            if process::Command::new("kill")
                .args(["-INT", &child.id().to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
            {
                let deadline = Instant::now() + Duration::from_secs(2);
                while Instant::now() < deadline {
                    if let Some(status) = child.try_wait()? {
                        return Ok((status, true));
                    }
                    thread::sleep(Duration::from_millis(25));
                }
            }
            let _ = child.kill();
            return child.wait().map(|status| (status, true));
        }
        thread::sleep(Duration::from_millis(30));
    }
}

#[derive(Default)]
struct Pipeline(Vec<String>);

impl Pipeline {
    fn add(&mut self, value: impl AsRef<str>) {
        self.0
            .extend(value.as_ref().split_ascii_whitespace().map(str::to_owned));
    }

    fn property(&mut self, name: &str, value: &str) {
        // gst-launch serializes the token back into a pipeline description before parsing.
        let value = value.replace('\\', "\\\\").replace('"', "\\\"");
        self.0.push(format!("{name}=\"{value}\""));
    }

    fn path(&mut self, name: &str, path: &Path) -> Result<()> {
        self.property(name, path.to_str().ok_or("GStreamer paths must be UTF-8")?);
        Ok(())
    }

    fn sources(&mut self, session: &Session) -> Result<(bool, bool)> {
        let (width, height) = session.size;
        let fps = session.fps;
        let with_audio = !session.preview_only;
        let mut audio = false;
        let mut timed = false;
        match &session.input {
            Input::Window { .. } => return Err("Game window capture uses FFmpeg".into()),
            Input::TestPattern => {
                timed = true;
                let video_count = sample_count(session.seconds, u64::from(fps))?;
                let audio_count = sample_count(session.seconds, 100)?;
                self.add(format!("videotestsrc is-live=true num-buffers={video_count} pattern=ball ! video/x-raw,width={width},height={height},framerate={fps}/1 ! queue ! identity name=video"));
                if with_audio {
                    self.add(format!("audiotestsrc is-live=true num-buffers={audio_count} samplesperbuffer=480 freq=440 volume=0.18 ! audio/x-raw,rate=48000 ! queue ! identity name=audio"));
                    audio = true;
                }
            }
            Input::File(path) => {
                let path = std::path::absolute(path)?;
                if !path.is_file() {
                    return Err("Select an existing input media file".into());
                }
                let (video_track, audio_track) = discover(&path)?;
                if !video_track {
                    return Err("GStreamer found no supported video track in the input".into());
                }
                self.add("filesrc");
                self.path("location", &path)?;
                let sync = session.camera.is_none();
                self.add(format!("! decodebin name=input input. ! video/x-raw ! queue ! identity sync={sync} name=video"));
                if with_audio && audio_track {
                    self.add("input. ! audio/x-raw ! queue ! identity sync=true name=audio");
                    audio = true;
                }
            }
            Input::DirectShow(video, device) => {
                if !cfg!(windows) {
                    return Err(
                        "Capture devices through Media Foundation are available on Windows".into(),
                    );
                }
                if video.is_empty() {
                    return Err("Select a valid Media Foundation video device".into());
                }
                self.add("mfvideosrc");
                if let Some(path) = video.strip_prefix("path:") {
                    self.property("device-path", path);
                } else if video != "default" {
                    self.property("device-name", video);
                }
                let requested = match session.capture_size {
                    CaptureSize::MatchOutput => Some(session.size),
                    CaptureSize::Fixed(size) => Some(size),
                    CaptureSize::Auto => None,
                };
                if let Some((width, height)) = requested {
                    self.add("! capsfilter");
                    self.property("caps", &format!("video/x-raw,width={width},height={height},framerate={fps}/1;image/jpeg,width={width},height={height},framerate={fps}/1"));
                }
                self.add("! decodebin caps=video/x-raw ! queue max-size-buffers=4 max-size-bytes=10485760 max-size-time=150000000 leaky=downstream ! identity name=video");
                if with_audio && let Some(device) = device {
                    self.add("wasapi2src");
                    if device != "default" {
                        self.property("device", device);
                    }
                    self.add("! queue ! identity name=audio");
                    audio = true;
                }
            }
        }
        Ok((audio, timed))
    }

    fn preprocess(&mut self, session: &Session) -> Result<()> {
        let (width, height) = session.size;
        let fps = session.fps;
        let method = match session.quality {
            Quality::Fast => "bilinear",
            Quality::Balanced => "4-tap",
            Quality::Detail => "lanczos",
        };
        let adjust_rate = !matches!(session.input, Input::TestPattern);
        self.add("video.");
        if adjust_rate {
            // Discard surplus source frames before paying for scaling or color conversion.
            self.add(format!("! videorate drop-only=true max-rate={fps}"));
        }
        self.add(format!(
            "! videoconvertscale add-borders=true method={method}"
        ));
        if adjust_rate {
            // Fill brief holes without catching up a long stall. Allow one output
            // interval to finish the duration of the last source frame.
            let interval = 1_000_000_000_u64.div_ceil(u64::from(fps));
            self.add(format!("! videorate skip-to-first=true max-duplication-time=250000000 max-closing-segment-duplication-duration={interval}"));
        }
        self.add(format!("! video/x-raw,format=I420,width={width},height={height},framerate={fps}/1,pixel-aspect-ratio=1/1"));
        if let Some(overlay) = &session.overlay {
            self.add(format!(
                "! gdkpixbufoverlay overlay-width={width} overlay-height={height} alpha={}",
                f64::from(session.overlay_opacity) / 100.0
            ));
            self.path("location", &std::path::absolute(overlay)?)?;
        }
        if let Some(camera) = &session.camera {
            self.inset(
                camera,
                width,
                height,
                fps,
                matches!(session.input, Input::File(_)),
            )?;
        } else {
            self.add("! tee name=program");
        }
        Ok(())
    }

    fn inset(
        &mut self,
        camera: &Camera,
        width: u16,
        height: u16,
        fps: u16,
        pace: bool,
    ) -> Result<()> {
        let inset_width = ((width / 4) & !1).max(2);
        let inset_height = ((height / 4) & !1).max(2);
        let margin = (width / 100).min(height / 8);
        let x = width.saturating_sub(inset_width + margin);
        let y = height.saturating_sub(inset_height + margin);
        self.add("! queue ! videoconvert ! video/x-raw,format=BGRA ! mix.sink_0");
        self.add(format!("compositor name=mix background=black sink_1::xpos={x} sink_1::ypos={y} sink_1::width={inset_width} sink_1::height={inset_height} sink_1::sizing-policy=keep-aspect-ratio ! video/x-raw,format=BGRA,width={width},height={height},framerate={fps}/1,pixel-aspect-ratio=1/1 ! videoconvert ! video/x-raw,format=I420,colorimetry=bt709,chroma-site=mpeg2 ! identity sync={pace} ! tee name=program"));
        match camera {
            Camera::File(path) => {
                self.add("filesrc");
                self.path("location", &std::path::absolute(path)?)?;
                self.add("! decodebin name=inset inset. ! video/x-raw");
            }
            Camera::Network(url) => match camera_protocol(url)? {
                "http" => {
                    self.add("souphttpsrc timeout=3 automatic-redirect=false do-timestamp=true");
                    self.property("location", url);
                    self.add("! multipartdemux single-stream=true ! jpegdec");
                }
                "rtsp" => {
                    self.add("rtspsrc protocols=tcp tcp-timeout=3000000 latency=150");
                    self.property("location", url);
                    self.add("! application/x-rtp,media=video ! decodebin");
                }
                _ => unreachable!("validated camera protocol"),
            },
        }
        self.add("! queue max-size-buffers=3 max-size-time=0 max-size-bytes=0 ! videoconvert ! video/x-raw,format=BGRA ! mix.sink_1");
        Ok(())
    }

    fn preview(&mut self, session: &Session, preview: &Preview) {
        let (width, height) = session.preview_size;
        let fps = session.preview_fps.min(session.fps);
        let scaler = if session.preview_quality >= 90 {
            "lanczos"
        } else {
            "bilinear"
        };
        self.add(format!("program. ! queue max-size-buffers=2 max-size-bytes=0 max-size-time=0 leaky=downstream ! videorate drop-only=true max-rate={fps} ! videoconvertscale add-borders=true method={scaler} ! video/x-raw,width={width},height={height},framerate={fps}/1,pixel-aspect-ratio=1/1"));
        match preview {
            Preview::Raw { pixel_bytes, .. } => {
                let format = if *pixel_bytes == 3 { "BGR" } else { "BGRA" };
                self.add(format!("! capsfilter caps=video/x-raw,format={format}"));
            }
            Preview::Jpeg { .. } => {
                self.add(format!(
                    "! jpegenc quality={} ! multipartmux boundary=smash-media-preview",
                    session.preview_quality
                ));
            }
        }
        self.add("! fdsink fd=1 sync=false async=false");
    }

    fn record(
        &mut self,
        session: &Session,
        path: &Path,
        audio: bool,
        relay_port: Option<u16>,
    ) -> Result<&'static str> {
        let (encoder, configuration) = resolve_encoder(session)?;
        self.add("program. ! queue max-size-buffers=2 max-size-bytes=0 max-size-time=0 leaky=downstream ! identity name=smash-clock silent=false ! fakesink sync=false async=false");
        self.add(
            "program. ! queue max-size-buffers=4 max-size-bytes=10485760 max-size-time=150000000",
        );
        if encoder != "x264enc" {
            self.add("! videoconvert ! video/x-raw,format=NV12");
        }
        self.add(format!(
            "! {encoder} {configuration} ! video/x-h264,profile=high ! tee name=video_out"
        ));
        if audio {
            let volume = f64::from(session.audio_volume) / 100.0;
            self.add(format!("audio. ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=48000,channels=2 ! volume volume={volume}"));
            if session.audio_meter || session.audio_peaks {
                self.add("! level name=smash-level interval=100000000");
            }
            self.add("! voaacenc bitrate=160000 ! tee name=audio_out");
        }
        let streamable = cfg!(windows)
            && (!matches!(session.input, Input::TestPattern) || session.seconds.is_none());
        self.add(format!(
            "matroskamux name=mkv streamable={streamable} ! filesink sync=false"
        ));
        self.path("location", path)?;
        self.add("video_out. ! queue ! h264parse ! video/x-h264,stream-format=avc,alignment=au ! mkv.video_0");
        if audio {
            self.add("audio_out. ! queue ! aacparse ! audio/mpeg,mpegversion=4,stream-format=raw ! mkv.audio_0");
        }
        if let Some(port) = relay_port {
            self.add(format!("mpegtsmux name=ts alignment=7 ! udpsink host=127.0.0.1 port={port} sync=false async=false"));
            self.add("video_out. ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=2000000000 leaky=downstream ! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au ! ts.");
            if audio {
                self.add("audio_out. ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=2000000000 leaky=downstream ! aacparse ! audio/mpeg,mpegversion=4,stream-format=adts ! ts.");
            }
        }
        Ok(encoder)
    }
}

fn resolve_encoder(session: &Session) -> Result<(&'static str, String)> {
    let bitrate = session.bitrate;
    let keyframe = session.fps.saturating_mul(2);
    let (preset, threads, lookahead, vbv, refine, amd_preset) = match session.quality {
        Quality::Fast => ("superfast", 4, 0, 600, "", "speed"),
        Quality::Balanced => ("veryfast", 6, 0, 1_000, "", "balanced"),
        Quality::Detail => ("fast", 8, 6, 1_000, ":aq-mode=3:aq-strength=1.1", "quality"),
    };
    let config = |encoder| match encoder {
        Encoder::Nvidia => (
            "nvh264enc",
            format!(
                "bitrate={bitrate} gop-size={keyframe} rc-mode=cbr zerolatency=true repeat-sequence-header=true"
            ),
        ),
        Encoder::Amd => (
            "amfh264enc",
            format!(
                "bitrate={bitrate} gop-size={keyframe} rate-control=cbr usage=low-latency preset={amd_preset}"
            ),
        ),
        Encoder::Intel => (
            "qsvh264enc",
            format!("bitrate={bitrate} gop-size={keyframe} rate-control=cbr b-frames=0"),
        ),
        _ => (
            "x264enc",
            format!(
                "bitrate={bitrate} key-int-max={keyframe} speed-preset={preset} threads={threads} tune=zerolatency rc-lookahead={lookahead} vbv-buf-capacity={vbv} option-string=scenecut=0{refine}"
            ),
        ),
    };
    let candidates: &[_] = match session.encoder {
        Encoder::Auto => &[Encoder::Amd, Encoder::Nvidia, Encoder::Intel],
        Encoder::Cpu => &[],
        Encoder::Amd => &[Encoder::Amd],
        Encoder::Nvidia => &[Encoder::Nvidia],
        Encoder::Intel => &[Encoder::Intel],
    };
    for &candidate in candidates {
        let (encoder, configuration) = config(candidate);
        if probe_encoder(session, encoder, &configuration) {
            return Ok((encoder, configuration));
        }
        if !matches!(session.encoder, Encoder::Auto) {
            return Err(format!("GStreamer could not initialize {encoder} with these settings. Use --encoder auto or cpu for CPU fallback.").into());
        }
    }
    Ok(config(Encoder::Cpu))
}

fn probe_encoder(session: &Session, encoder: &str, configuration: &str) -> bool {
    let (width, height) = session.size;
    let caps = format!(
        "video/x-raw,format=NV12,width={width},height={height},framerate={}/1",
        session.fps
    );
    let child = gst::command("gst-launch-1.0")
        .args([
            "-q",
            "videotestsrc",
            "num-buffers=2",
            "!",
            &caps,
            "!",
            encoder,
        ])
        .args(configuration.split_ascii_whitespace())
        .args([
            "!",
            "video/x-h264,profile=high",
            "!",
            "fakesink",
            "sync=false",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(3) {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

fn sample_count(seconds: Option<u64>, rate: u64) -> Result<i32> {
    match seconds {
        Some(seconds) => seconds
            .checked_mul(rate)
            .and_then(|buffers| i32::try_from(buffers).ok())
            .ok_or_else(|| "Duration exceeds the GStreamer test source limit".into()),
        None => Ok(-1),
    }
}

fn discover(path: &Path) -> Result<(bool, bool)> {
    let output = gst::command("gst-discoverer-1.0")
        .args(["-t", "5", "--"])
        .arg(path)
        .output()
        .map_err(|error| format!("Could not start gst-discoverer-1.0: {error}"))?;
    if !output.status.success() {
        return Err("Could not discover input streams using GStreamer".into());
    }
    let listing = String::from_utf8_lossy(&output.stdout);
    Ok((
        listing
            .lines()
            .any(|line| line.trim_start().starts_with("video #")),
        listing
            .lines()
            .any(|line| line.trim_start().starts_with("audio #")),
    ))
}

fn relay(port: u16, destination: &str, audio: bool, done: &AtomicBool) {
    let mut graph = Pipeline::default();
    graph.add(format!("udpsrc address=127.0.0.1 port={port} reuse=false caps=video/mpegts,systemstream=true,packetsize=188 ! tsdemux name=demux latency=100 flvmux name=flv streamable=true ! watchdog timeout=4500 ! rtmp2sink async=false timeout=5 sync=false tls-validation-flags=validate-all"));
    graph.property("location", destination);
    graph.add("demux. ! video/x-h264 ! queue ! h264parse ! video/x-h264,stream-format=avc,alignment=au ! flv.video");
    if audio {
        graph.add("demux. ! audio/mpeg,mpegversion=4 ! queue ! aacparse ! audio/mpeg,mpegversion=4,stream-format=raw ! flv.audio");
    }
    while !done.load(Ordering::Relaxed) {
        let child = gst::command("gst-launch-1.0")
            .arg("-q")
            .args(&graph.0)
            .env("LC_ALL", "C")
            .env_remove("GST_DEBUG")
            .env_remove("GST_DEBUG_FILE")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();
        let Ok(mut child) = child else {
            eprintln!("Could not launch the GStreamer RTMP sender. Recording continues.");
            return;
        };
        let stderr = child.stderr.take().expect("piped relay diagnostics");
        let failed = AtomicBool::new(false);
        thread::scope(|scope| {
            let failed = &failed;
            scope.spawn(move || {
                for line in BufReader::new(stderr)
                    .lines()
                    .map_while(std::result::Result::ok)
                {
                    // Drop diagnostics instead of logging a potentially credential-bearing URL.
                    if line.starts_with("ERROR") || line.contains("erroneous pipeline") {
                        failed.store(true, Ordering::Relaxed);
                    }
                }
            });
            loop {
                // Some GStreamer sinks report a fatal error before blocking during shutdown.
                if done.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                match child.try_wait() {
                    Ok(None) => thread::sleep(Duration::from_millis(100)),
                    Ok(Some(_)) => break,
                    Err(_) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        });
        if done.load(Ordering::Relaxed) {
            return;
        }
        eprintln!("RTMP output stopped; retrying. Recording continues.");
        for _ in 0..5 {
            if done.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

enum Preview {
    Raw {
        port: u16,
        width: u16,
        height: u16,
        pixel_bytes: usize,
    },
    Jpeg {
        path: PathBuf,
    },
}

impl Preview {
    fn for_session(session: &Session) -> Result<Option<Self>> {
        if let Some(port) = session.preview_port {
            Ok(Some(Self::Raw {
                port,
                width: session.preview_size.0,
                height: session.preview_size.1,
                pixel_bytes: if session.preview_bgr24 { 3 } else { 4 },
            }))
        } else if let Some(path) = &session.preview_image {
            Ok(Some(Self::Jpeg {
                path: std::path::absolute(path)?,
            }))
        } else {
            Ok(None)
        }
    }

    fn forward(self, mut input: impl Read) {
        match self {
            Self::Raw {
                port,
                width,
                height,
                pixel_bytes,
            } => {
                let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
                if let Ok(mut socket) =
                    TcpStream::connect_timeout(&addr, Duration::from_millis(250))
                {
                    let _ = socket.set_write_timeout(Some(Duration::from_millis(120)));
                    let row = usize::from(width) * pixel_bytes;
                    let stride = row.next_multiple_of(4);
                    let mut frame = vec![0; stride * usize::from(height)];
                    while input.read_exact(&mut frame).is_ok() {
                        if stride != row {
                            for index in 1..usize::from(height) {
                                frame
                                    .copy_within(index * stride..index * stride + row, index * row);
                            }
                        }
                        if socket
                            .write_all(&frame[..row * usize::from(height)])
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                let _ = io::copy(&mut input, &mut io::sink());
            }
            Self::Jpeg { path } => {
                let temp = path.with_extension(format!("{}.gst-jpeg", process::id()));
                let mut input = BufReader::new(input);
                let _ = forward_jpeg(&mut input, &path, &temp);
                let _ = fs::remove_file(temp);
                let _ = io::copy(&mut input, &mut io::sink());
            }
        }
    }
}

fn forward_jpeg(input: &mut impl BufRead, path: &Path, temp: &Path) -> io::Result<()> {
    let mut line = String::new();
    let mut frame = Vec::new();
    let mut length = None;
    while input.read_line(&mut line)? > 0 {
        if let Some(value) = line.strip_prefix("Content-Length: ") {
            length = value
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|length| *length <= 16 * 1024 * 1024);
        } else if line == "\r\n"
            && let Some(length) = length.take()
        {
            frame.resize(length, 0);
            input.read_exact(&mut frame)?;
            if fs::write(temp, &frame).is_ok() {
                let _ = fs::rename(temp, path);
            }
        }
        line.clear();
    }
    Ok(())
}
