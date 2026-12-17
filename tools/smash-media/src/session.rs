use std::{
    env,
    error::Error,
    fs,
    io::{self, BufRead, BufReader, Write},
    net::{Ipv4Addr, UdpSocket},
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    highlight::{AudioPeaks, Highlights, Request},
    live_link,
    markers::{Marker, MarkerSheet},
    stream,
    video::{Encoder, Quality},
    window_input,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub enum Input {
    TestPattern,
    DirectShow(String, Option<String>),
    Window { hwnd: u64, pid: u32, audio: bool },
    File(PathBuf),
}

pub enum Camera {
    Network(String),
    File(PathBuf),
}

impl Camera {
    fn add_input(&self, command: &mut Command) -> Result<()> {
        command.args(["-thread_queue_size", "16"]);
        match self {
            Self::File(path) => {
                command.args(["-re", "-i"]).arg(path.canonicalize()?);
            }
            Self::Network(url) => {
                let protocol = camera_protocol(url)?;
                match protocol {
                    "http" => {
                        command.args(["-rw_timeout", "3000000", "-f", "mpjpeg"]);
                    }
                    "rtsp" => {
                        command.args([
                            "-rtsp_transport",
                            "tcp",
                            "-timeout",
                            "3000000",
                            "-f",
                            "rtsp",
                        ]);
                    }
                    _ => return Err("Use HTTP multipart JPEG or RTSP for the camera".into()),
                }
                command.args(["-i", url]);
            }
        }
        Ok(())
    }
}

pub(crate) fn camera_protocol(url: &str) -> Result<&str> {
    let (protocol, address) = url
        .split_once("://")
        .ok_or("Use http:// or rtsp:// for the camera")?;
    let host = address.split('/').next().unwrap_or("");
    let (ip, port) = host.rsplit_once(':').unwrap_or((host, ""));
    let ip: Ipv4Addr = ip
        .parse()
        .map_err(|_| "Use the camera's local IPv4 address")?;
    if !(ip.is_private() || ip.is_loopback())
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
        || address.contains(['@', '#'])
        || (!port.is_empty() && port.parse::<u16>().ok().filter(|n| *n > 0).is_none())
    {
        return Err("Use a private IPv4 camera URL without credentials".into());
    }
    if !matches!(protocol, "http" | "rtsp") {
        return Err("Use HTTP multipart JPEG or RTSP for the camera".into());
    }
    Ok(protocol)
}

#[derive(Clone, Copy)]
pub enum CaptureSize {
    MatchOutput,
    Auto,
    Fixed((u16, u16)),
}

pub struct Session {
    pub input: Input,
    pub output_dir: PathBuf,
    pub size: (u16, u16),
    pub fps: u16,
    pub seconds: Option<u64>,
    pub stream: bool,
    pub live: Option<live_link::Options>,
    pub highlight_seconds: Option<u16>,
    pub audio_peaks: bool,
    pub audio_meter: bool,
    pub audio_volume: u16,
    pub encoder: Encoder,
    pub quality: Quality,
    pub bitrate: u32,
    pub capture_size: CaptureSize,
    pub preview_image: Option<PathBuf>,
    pub preview_port: Option<u16>,
    pub preview_bgr24: bool,
    pub preview_only: bool,
    pub preview_size: (u16, u16),
    pub preview_fps: u16,
    pub preview_quality: u8,
    pub overlay: Option<PathBuf>,
    pub overlay_opacity: u8,
    pub camera: Option<Camera>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            input: Input::TestPattern,
            output_dir: "recordings".into(),
            size: (1920, 1080),
            fps: 60,
            seconds: None,
            stream: false,
            live: None,
            highlight_seconds: None,
            audio_peaks: false,
            audio_meter: false,
            audio_volume: 100,
            encoder: Encoder::Cpu,
            quality: Quality::Balanced,
            bitrate: 6000,
            capture_size: CaptureSize::MatchOutput,
            preview_image: None,
            preview_port: None,
            preview_bgr24: false,
            preview_only: false,
            preview_size: (640, 360),
            preview_fps: 30,
            preview_quality: 84,
            overlay: None,
            overlay_opacity: 100,
            camera: None,
        }
    }
}

impl Session {
    pub fn run(self, backend: Option<crate::MediaBackend>) -> Result<()> {
        let (width, height) = self.size;
        if !valid_size(self.size) {
            return Err("Use even dimensions between 2x2 and 3840x2160".into());
        }
        if let CaptureSize::Fixed(size) = self.capture_size
            && !valid_size(size)
        {
            return Err("Capture size must use even dimensions up to 3840x2160".into());
        }
        if !matches!(self.capture_size, CaptureSize::MatchOutput)
            && !matches!(self.input, Input::DirectShow(..))
        {
            return Err("--capture-size requires --video-device".into());
        }
        if !(500..=100_000).contains(&self.bitrate) {
            return Err("Use --bitrate between 500 and 100000 kbps".into());
        }
        if !(1..=120).contains(&self.fps) || self.seconds == Some(0) {
            return Err("Use 1–120 fps and a positive duration".into());
        }
        if self.audio_peaks && self.highlight_seconds.is_none() {
            return Err("--audio-peaks requires --highlights".into());
        }
        if self.audio_volume > 100 {
            return Err("Use --audio-volume between 0 and 100".into());
        }
        if !valid_size(self.preview_size)
            || self.preview_size.0 > 1920
            || self.preview_size.1 > 1080
            || !(1..=60).contains(&self.preview_fps)
            || !(1..=100).contains(&self.preview_quality)
        {
            return Err(
                "Preview requires even dimensions up to 1920x1080, 1-60 fps, and quality 1-100"
                    .into(),
            );
        }
        if self.overlay_opacity > 100 {
            return Err("Use --overlay-opacity between 0 and 100".into());
        }
        let overlay = self.overlay.as_deref().map(validate_overlay).transpose()?;
        let composited = self.camera.is_some() || overlay.is_some();
        let preview = self
            .preview_image
            .as_ref()
            .map(std::path::absolute)
            .transpose()?;
        if self.preview_port == Some(0) || (preview.is_some() && self.preview_port.is_some()) {
            return Err("Choose either --preview-image or a nonzero --preview-port".into());
        }
        if self.preview_bgr24 && self.preview_port.is_none() {
            return Err("--preview-bgr24 requires --preview-port".into());
        }
        let has_preview = preview.is_some() || self.preview_port.is_some();
        if preview.as_ref().is_some_and(|path| {
            path.exists() || !path.parent().is_some_and(|parent| parent.is_dir())
        }) {
            return Err("Preview image must be a new file in an existing directory".into());
        }
        if let Some(options) = &self.live {
            if self.preview_only || self.stream {
                return Err("A live link requires recording without RTMP".into());
            }
            if width > 1280 || height > 720 || self.fps > 30 || self.bitrate > 2500 {
                return Err("Live link limit: 1280x720, 30 fps, 2500 kbps".into());
            }
            if options.game_audio
                && !matches!(
                    &self.input,
                    Input::DirectShow(_, Some(_))
                        | Input::TestPattern
                        | Input::Window { audio: true, .. }
                )
            {
                return Err(
                    "Game audio needs an explicitly selected DirectShow device or game window"
                        .into(),
                );
            }
            if !ffmpeg()
                .arg("-version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
            {
                return Err("FFmpeg is required for live links".into());
            }
        } else if !matches!(&self.input, Input::Window { .. })
            && crate::MediaBackend::use_gstreamer(backend)?
        {
            return crate::gst_capture::run(self);
        }
        if matches!(&self.input, Input::Window { .. }) {
            if width > 2560 || height > 1440 || self.fps > 60 {
                return Err("Game window capture supports up to 2560x1440 and 60 fps".into());
            }
        }
        let window = match &self.input {
            Input::Window { hwnd, pid, audio } => Some(window_input::Feeds::start(
                *hwnd,
                *pid,
                self.size,
                self.fps,
                *audio && !self.preview_only,
            )?),
            _ => None,
        };
        if self.preview_only {
            if !has_preview {
                return Err("Preview requires --preview-image or --preview-port".into());
            }
            if self.stream || self.highlight_seconds.is_some() {
                return Err("Preview does not accept streaming or highlights".into());
            }
            let mut command = ffmpeg();
            command.args(["-hide_banner", "-loglevel", "warning", "-nostats", "-n"]);
            self.limit_filters(&mut command);
            self.add_input(&mut command, false, window.as_ref())?;
            if composited {
                self.add_composition(&mut command, overlay.as_deref(), false, true)?;
            }
            self.add_preview(&mut command, preview.as_deref(), composited);
            if !command.status()?.success() {
                return Err("FFmpeg could not start the preview".into());
            }
            return Ok(());
        }
        let url = if self.stream {
            let url = env::var_os("STREAM_SMASH_RTMP_URL")
                .or_else(|| env::var_os("SMASH_MEDIA_RTMP_URL"))
                .and_then(|url| url.into_string().ok())
                .ok_or("Set SMASH_MEDIA_RTMP_URL or STREAM_SMASH_RTMP_URL before streaming")?;
            stream::validate_url(&url)?;
            Some(url)
        } else {
            None
        };
        let mut command = ffmpeg();
        command.args([
            "-hide_banner",
            "-loglevel",
            "warning",
            "-nostats",
            "-n",
            "-progress",
            "pipe:1",
        ]);
        self.limit_filters(&mut command);
        let audio_map = self.add_input(&mut command, true, window.as_ref())?;
        if composited {
            self.add_composition(&mut command, overlay.as_deref(), true, has_preview)?;
        }
        command.args([
            "-map",
            if composited { "[program]" } else { "0:v:0" },
            "-map",
            audio_map,
        ]);
        let track_audio = self.audio_peaks || self.audio_meter;
        if track_audio || self.audio_volume != 100 {
            let mut filter = format!("volume={}", f64::from(self.audio_volume) / 100.0);
            if track_audio {
                filter.push(',');
                filter.push_str(AudioPeaks::FILTER);
            }
            command.args(["-af", &filter]);
        }
        if let Some(seconds) = self.seconds {
            command.args(["-t", &seconds.to_string()]);
        }
        if !composited && self.needs_scaling() {
            command.args(["-vf", &self.program_filter()]);
        }
        let encoder = self
            .encoder
            .resolve(self.size, self.fps, self.bitrate, self.quality)
            .map_err(|error| format!("Could not probe FFmpeg encoders: {error}"))?;
        // Keep HLS cuts aligned with keyframes, even on hardware encoders.
        let gop_seconds = if self.live.is_some() {
            live_link::SEGMENT_SECONDS
        } else {
            2
        };
        encoder.configure(
            &mut command,
            self.fps * gop_seconds,
            self.bitrate,
            self.quality,
        );
        command.args([
            "-r",
            &self.fps.to_string(),
            "-force_key_frames",
            &format!("expr:gte(t,n_forced*{gop_seconds})"),
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-ar",
            "48000",
        ]);
        let name = format!(
            "StreamSmash-{}-{}.mkv",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),
            process::id()
        );
        fs::create_dir_all(&self.output_dir)?;
        let output_dir = self.output_dir.canonicalize()?;
        let path = output_dir.join(&name);
        let highlights = self
            .highlight_seconds
            .map(|seconds| Highlights::new(&output_dir, &name, seconds))
            .transpose()?;
        let relay = if let Some(url) = url {
            let address = UdpSocket::bind("127.0.0.1:0")?.local_addr()?;
            Some((address, url))
        } else {
            None
        };
        let link = self
            .live
            .as_ref()
            .map(|options| live_link::Live::start(&output_dir, &name, options))
            .transpose()?;
        if relay.is_some() || highlights.is_some() || link.is_some() {
            let mut output = format!("[f=matroska:onfail=abort]{name}");
            if let Some((address, _)) = relay {
                output.push_str(&format!(
                    "|[f=mpegts:onfail=ignore:bsfs/v=h264_mp4toannexb]udp://{address}?pkt_size=1316"
                ));
            }
            if let Some(ref highlights) = highlights {
                output.push_str(&highlights.output());
            }
            if let (Some(link), Some(options)) = (&link, &self.live) {
                output.push_str(&link.output(options.game_audio));
            }
            command.args(["-f", "tee", &output]);
        } else {
            command.arg(&name);
        }
        if has_preview {
            self.add_preview(&mut command, preview.as_deref(), composited);
        }
        command
            .current_dir(&output_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| format!("Could not start FFmpeg: {error}"))?;
        println!("Recording: {}", path.display());
        println!(
            "Encoder: {} | {width}x{height} {} fps | {} kbps target",
            encoder.name(),
            self.fps,
            self.bitrate
        );
        if self.stream {
            println!("RTMP output enabled. Check the receiving service for live status.");
        }
        let stderr = child.stderr.take().expect("piped diagnostics");
        let stdout = child.stdout.take().expect("piped progress");
        let mut stdin = child.stdin.take().expect("piped controls");
        let (save, requests) = std::sync::mpsc::sync_channel(4);
        let manual = save.clone();
        let can_save = highlights.is_some();
        let media_clock = Arc::new(AtomicU64::new(u64::MAX));
        let marker_clock = Arc::clone(&media_clock);
        let mut marker_sheet = MarkerSheet::new(path.clone());
        thread::spawn(move || {
            for line in io::stdin()
                .lock()
                .lines()
                .map_while(std::result::Result::ok)
            {
                match line.trim() {
                    "q" => {
                        let _ = stdin.write_all(b"q\n");
                        break;
                    }
                    "h" if can_save => {
                        if manual.try_send(Request::Manual).is_err() {
                            eprintln!("Highlight unavailable: request queue is full.");
                        }
                    }
                    "h" => eprintln!("Start recording with --highlights to save a highlight."),
                    command => {
                        if let Some(marker) = Marker::from_command(command) {
                            let time = marker_clock.load(Ordering::Relaxed);
                            if time == u64::MAX {
                                eprintln!(
                                    "Marker unavailable: recording has no media timestamp yet."
                                );
                            } else if let Err(error) = marker_sheet.add(marker, time) {
                                eprintln!("Marker unavailable: {error}");
                            }
                        }
                    }
                }
            }
        });
        let retries = AtomicU64::new(0);
        let done = AtomicBool::new(false);
        let finalized = AtomicBool::new(false);
        let result = thread::scope(|scope| {
            if let Some(window) = &window {
                let done = &done;
                scope.spawn(move || window.stop_on_source_end(done));
            }
            let diagnostics = scope.spawn(|| {
                let mut peaks = AudioPeaks::default();
                let mut meter_samples = 0;
                for line in BufReader::new(stderr)
                    .lines()
                    .map_while(std::result::Result::ok)
                {
                    if track_audio {
                        if let Some(level) = line.strip_prefix("lavfi.astats.Overall.RMS_level=") {
                            if let Ok(level) = level.parse::<f64>() {
                                if self.audio_peaks && peaks.update(level) {
                                    let _ = save.try_send(Request::AudioPeak);
                                }
                                meter_samples += 1;
                                if self.audio_meter && meter_samples % 3 == 0 {
                                    println!("Audio level: {:.1}", level.max(-60.0));
                                }
                            }
                            continue;
                        }
                        if line.starts_with("frame:") && line.contains("pts_time:") {
                            continue;
                        }
                    }
                    eprintln!("{line}");
                }
            });
            scope.spawn(|| read_progress(stdout, &retries, &media_clock));
            if let Some((address, url)) = relay.as_ref() {
                scope.spawn(|| stream::relay(*address, url, self.bitrate, &done, &retries));
            }
            if let Some(ref highlights) = highlights {
                let done = &done;
                let finalized = &finalized;
                scope.spawn(move || highlights.run(requests, done, finalized));
            }
            let result = child.wait();
            diagnostics.join().expect("diagnostics thread");
            finalized.store(
                result.as_ref().is_ok_and(|status| status.success()),
                Ordering::Relaxed,
            );
            done.store(true, Ordering::Release);
            result
        })?;
        if !result.success() {
            return Err(format!(
                "FFmpeg exited with {result}. Check the recording: {}",
                path.display()
            )
            .into());
        }
        if fs::metadata(&path)?.len() == 0 {
            return Err("FFmpeg produced an empty recording".into());
        }
        println!("Saved: {}", path.display());
        Ok(())
    }

    fn directshow_size(&self) -> Option<(u16, u16)> {
        match self.capture_size {
            CaptureSize::MatchOutput => Some(self.size),
            CaptureSize::Auto => None,
            CaptureSize::Fixed(size) => Some(size),
        }
    }

    fn needs_scaling(&self) -> bool {
        match self.input {
            Input::TestPattern | Input::Window { .. } => false,
            Input::DirectShow(..) => self.directshow_size() != Some(self.size),
            Input::File(_) => true,
        }
    }

    fn program_filter(&self) -> String {
        let (width, height) = self.size;
        let method = self.quality.scale_filter();
        format!(
            "scale={width}:{height}:flags={method}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2"
        )
    }

    fn add_composition(
        &self,
        command: &mut Command,
        overlay: Option<&Path>,
        recording: bool,
        preview: bool,
    ) -> Result<()> {
        let (width, height) = self.size;
        let mut index = if recording
            && matches!(
                self.input,
                Input::TestPattern | Input::Window { audio: true, .. }
            ) {
            2
        } else {
            1
        };
        let opacity = f64::from(self.overlay_opacity) / 100.0;
        let input = if self.needs_scaling() {
            self.program_filter()
        } else {
            "null".into()
        };
        let outputs = match (recording, preview) {
            (true, true) => format!(
                ",split[program][monitor];[monitor]{}[preview]",
                self.preview_filter()
            ),
            (true, false) => "[program]".into(),
            (false, _) => format!(",{}[preview]", self.preview_filter()),
        };
        let mut graph = format!("[0:v:0]{input}[base];");
        let mut base = "[base]";
        if let Some(path) = overlay {
            command
                .args(["-f", "image2", "-pattern_type", "none", "-c:v", "png", "-i"])
                .arg(path);
            graph.push_str(&format!(
                "[{index}:v:0]scale={width}:{height}:flags=bilinear,format=rgba,colorchannelmixer=aa={opacity}[art];[base][art]overlay=alpha=straight:eof_action=repeat"
            ));
            index += 1;
            base = "[with_art]";
        }
        if let Some(camera) = self.camera.as_ref() {
            camera.add_input(command)?;
            let inset_width = ((width / 4) & !1).max(2);
            let inset_height = ((height / 4) & !1).max(2);
            let margin = (width / 100).min(height / 8);
            if overlay.is_some() {
                graph.push_str("[with_art];");
            }
            let fit = square_fit(inset_width, inset_height, "fast_bilinear");
            graph.push_str(&format!(
                "[{index}:v:0]fps=24,{fit}[inset];{base}[inset]overlay=x='max(0,W-w-{margin})':y='max(0,H-h-{margin})':eof_action=pass"
            ));
        }
        graph.push_str(&outputs);
        command.args(["-filter_complex", &graph]);
        Ok(())
    }

    fn preview_filter(&self) -> String {
        let (width, height) = self.size;
        let scale = (f64::from(self.preview_size.0) / f64::from(width))
            .min(f64::from(self.preview_size.1) / f64::from(height))
            .min(1.0);
        let (preview_width, preview_height) = if self.preview_port.is_some() {
            self.preview_size
        } else {
            (
                ((f64::from(width) * scale) as u16 & !1).max(2),
                ((f64::from(height) * scale) as u16 & !1).max(2),
            )
        };
        let fps = self.fps.min(self.preview_fps);
        let scaler = if self.preview_quality >= 90 {
            "lanczos"
        } else {
            "fast_bilinear"
        };
        let fit = square_fit(preview_width, preview_height, scaler);
        format!("fps={fps},{fit},pad={preview_width}:{preview_height}:(ow-iw)/2:(oh-ih)/2")
    }

    fn add_preview(&self, command: &mut Command, path: Option<&Path>, composited: bool) {
        if let Some(seconds) = self.seconds {
            command.args(["-t", &seconds.to_string()]);
        }
        command.args(["-map", if composited { "[preview]" } else { "0:v:0" }]);
        if !composited {
            command.args(["-vf", &self.preview_filter()]);
        }
        if let Some(port) = self.preview_port {
            // Queue complete frames separately so a slow or closed viewer cannot hold up recording.
            let output = format!(
                "[onfail=ignore:f=fifo:fifo_format=rawvideo:queue_size=2:drop_pkts_on_overflow=1]tcp://127.0.0.1:{port}?timeout=300000|[f=null]-"
            );
            command.args([
                "-an",
                "-c:v",
                "rawvideo",
                "-pix_fmt",
                if self.preview_bgr24 { "bgr24" } else { "bgra" },
                "-threads:v",
                "1",
                "-f",
                "tee",
                &output,
            ]);
            return;
        }
        let quantizer = 2 + (100 - self.preview_quality) / 4;
        command
            .args([
                "-an",
                "-c:v",
                "mjpeg",
                "-threads:v",
                "1",
                "-q:v",
                &quantizer.to_string(),
                "-f",
                "image2",
                "-update",
                "1",
                "-atomic_writing",
                "1",
            ])
            .arg(path.expect("JPEG preview path"));
    }

    fn add_input(
        &self,
        command: &mut Command,
        with_audio: bool,
        window: Option<&window_input::Feeds>,
    ) -> Result<&'static str> {
        match &self.input {
            Input::Window { .. } => {
                return Ok(window
                    .ok_or("Game window feed not started")?
                    .add_inputs(command, self.size, self.fps));
            }
            Input::TestPattern => {
                let (width, height) = self.size;
                let video = format!("testsrc2=size={width}x{height}:rate={}", self.fps);
                command.args(["-re", "-f", "lavfi", "-i", &video]);
                if with_audio {
                    command.args([
                        "-re",
                        "-f",
                        "lavfi",
                        "-i",
                        "sine=frequency=440:sample_rate=48000",
                    ]);
                }
                return Ok("1:a:0");
            }
            Input::DirectShow(video, audio) => {
                if !cfg!(windows) {
                    return Err("DirectShow is available on Windows".into());
                }
                if video.is_empty()
                    || video.contains(':')
                    || audio
                        .as_ref()
                        .is_some_and(|name| name.is_empty() || name.contains(':'))
                {
                    return Err(
                        "Use a valid DirectShow device name from the devices command".into(),
                    );
                }
                let mut devices = format!("video={video}");
                if with_audio && let Some(audio) = audio {
                    devices.push_str(&format!(":audio={audio}"));
                }
                let queue = self
                    .directshow_size()
                    .map_or_else(|| "256M".into(), |size| self.quality.capture_buffer(size));
                command.args(["-f", "dshow", "-rtbufsize", &queue]);
                if let Some((width, height)) = self.directshow_size() {
                    command.args([
                        "-video_size",
                        &format!("{width}x{height}"),
                        "-framerate",
                        &self.fps.to_string(),
                    ]);
                }
                command.args(["-i", &devices]);
            }
            Input::File(path) => {
                command.args(["-re", "-i"]).arg(path.canonicalize()?);
            }
        }
        Ok("0:a:0?")
    }

    fn limit_filters(&self, command: &mut Command) {
        let threads = self.quality.filter_threads();
        command.args([
            "-filter_threads",
            threads,
            "-filter_complex_threads",
            threads,
        ]);
    }
}

fn square_fit(width: u16, height: u16, scaler: &str) -> String {
    format!(
        "scale=w='max(2,min({width},trunc({height}*dar/2)*2))':h='max(2,min({height},trunc({width}/dar/2)*2))':flags={scaler},setsar=1"
    )
}

fn validate_overlay(path: &Path) -> Result<PathBuf> {
    use io::Read;
    let path = path.canonicalize()?;
    let mut header = [0u8; 24];
    let mut file = fs::File::open(&path)?;
    if file.metadata()?.len() > 32 * 1024 * 1024
        || file.read_exact(&mut header).is_err()
        || &header[..8] != b"\x89PNG\r\n\x1a\n"
        || &header[12..16] != b"IHDR"
        || header[16..24]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|bytes| !(1..=4096).contains(&u32::from_be_bytes(*bytes)))
    {
        return Err("Overlay must be a PNG up to 4096x4096 and 32 MiB".into());
    }
    Ok(path)
}

fn valid_size((width, height): (u16, u16)) -> bool {
    (2..=3840).contains(&width) && (2..=2160).contains(&height) && width % 2 == 0 && height % 2 == 0
}

pub fn list_devices(names_only: bool) -> Result<()> {
    if !cfg!(windows) {
        return Err("Device listing is available on Windows".into());
    }
    // The DirectShow device probe reports its list on stderr and normally exits nonzero.
    let output = ffmpeg()
        .args([
            "-hide_banner",
            "-list_devices",
            "true",
            "-f",
            "dshow",
            "-i",
            "dummy",
        ])
        .output()?;
    let listing = String::from_utf8_lossy(&output.stderr);
    let names = capture_names(&listing);
    if names.is_empty() {
        return Err(format!("No DirectShow devices found.\n{listing}").into());
    }
    if names_only {
        for (kind, name) in names {
            println!("{kind}\t{name}");
        }
    } else {
        eprint!("{listing}");
    }
    Ok(())
}

fn capture_names(listing: &str) -> Vec<(&'static str, &str)> {
    let mut names = Vec::new();
    for line in listing.lines() {
        let Some((_, message)) = line.split_once("] ") else {
            continue;
        };
        let Some(quoted) = message.strip_prefix('"') else {
            continue;
        };
        let Some((name, kind)) = quoted.rsplit_once("\" (") else {
            continue;
        };
        let kind = match kind {
            "video)" => "video",
            "audio)" => "audio",
            _ => continue,
        };
        if !name.contains(['\t', '\r', '\n']) && !names.contains(&(kind, name)) {
            names.push((kind, name));
        }
    }
    names
}

pub fn ffmpeg() -> Command {
    crate::Backend::Ffmpeg.managed_command("STREAM_SMASH_FFMPEG")
}

fn read_progress(stdout: impl io::Read, retries: &AtomicU64, media_clock: &AtomicU64) {
    let (mut frame, mut dropped, mut duplicated, mut elapsed) =
        ("0".into(), "0".into(), "0".into(), "00:00:00".into());
    let (mut fps, mut speed) = ("0.0".into(), "N/A".into());
    for line in BufReader::new(stdout)
        .lines()
        .map_while(std::result::Result::ok)
    {
        if let Some((key, value)) = line.split_once('=') {
            let value = value.trim();
            match key {
                "frame" => frame = value.to_owned(),
                "drop_frames" => dropped = value.to_owned(),
                "dup_frames" => duplicated = value.to_owned(),
                "out_time" => elapsed = value.to_owned(),
                "out_time_us" => {
                    if let Ok(micros) = value.parse::<i64>() {
                        media_clock.store(micros.max(0) as u64, Ordering::Relaxed);
                    }
                }
                "fps" => fps = value.to_owned(),
                "speed" => speed = value.to_owned(),
                "progress" => {
                    println!(
                        "{elapsed} | frames {frame} | encoder dropped {dropped} | duplicated {duplicated} | RTMP retries {} | fps {fps} | speed {speed}",
                        retries.load(Ordering::Relaxed)
                    );
                }
                _ => {}
            }
        }
    }
}
