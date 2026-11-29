use std::{
    error::Error,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use crate::highlight::Request;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const PART_SECONDS: u16 = 2;

pub(crate) struct Replay {
    recording: PathBuf,
    parts: Scratch,
    count: u16,
}

impl Replay {
    pub(crate) fn new(recording: &Path, seconds: u16) -> Result<Self> {
        if !matches!(seconds, 10 | 30 | 60) {
            return Err("Use a 10, 30, or 60 second replay buffer".into());
        }
        let recording = std::path::absolute(recording)?;
        let parts = Scratch::new(recording.with_extension("smash-replay"))?;
        Ok(Self {
            recording,
            parts,
            count: seconds / PART_SECONDS,
        })
    }

    pub(crate) fn pipeline_args(&self, audio: bool) -> Result<Vec<String>> {
        let path = self
            .parts
            .0
            .to_str()
            .ok_or("GStreamer paths must be UTF-8")?;
        let pattern = Path::new(&path.replace('%', "%%")).join("part-%010d.mkv");
        let mut args = tokens("splitmuxsink name=replay muxer=matroskamux max-size-bytes=0");
        args.push(path_property(&pattern)?);
        args.push(format!(
            "max-size-time={}",
            u64::from(PART_SECONDS) * 1_000_000_000
        ));
        // One active part plus one spare gives the snapshot time to retain the oldest part.
        args.push(format!("max-files={}", self.count + 2));
        args.extend(tokens("video_out. ! queue ! h264parse ! video/x-h264,stream-format=avc,alignment=au ! replay.video"));
        if audio {
            args.extend(tokens("audio_out. ! queue ! aacparse ! audio/mpeg,mpegversion=4,stream-format=raw ! replay.audio_0"));
        }
        Ok(args)
    }

    pub(crate) fn run_requests(&self, requests: Receiver<Request>, audio: bool, done: &AtomicBool) {
        let mut sequence = 0_u64;
        while !done.load(Ordering::Relaxed) {
            match requests.recv_timeout(Duration::from_millis(100)) {
                Ok(request) => {
                    sequence += 1;
                    let (label, suffix) = match request {
                        Request::Manual => ("Highlight", ""),
                        Request::AudioPeak => ("Audio highlight", "-Audio"),
                    };
                    match self.save(audio, sequence, suffix) {
                        Ok(path) => println!("{label} saved: {}", path.display()),
                        Err(error) => eprintln!("{label} unavailable: {error}"),
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn save(&self, audio: bool, sequence: u64, suffix: &str) -> Result<PathBuf> {
        let snapshot = Scratch::new(self.parts.0.join(format!("snapshot-{sequence:03}")))?;
        let parts = self.completed_parts()?;
        for (index, file) in parts.iter().enumerate() {
            let target = snapshot.0.join(format!("part-{index:010}.mkv"));
            match fs::hard_link(file, &target) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    return Err("Replay rotated while saving. Try again.".into());
                }
                Err(_) => {
                    fs::copy(file, target)?;
                }
            }
        }
        let stem = self
            .recording
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or("Replay recording basename must be Unicode")?;
        let destination = self
            .recording
            .with_file_name(format!("{stem}-Highlight-{sequence:03}{suffix}.mkv"));
        crate::convert::write_new(&destination, "mkv", |temporary| {
            let mut mux = crate::gst::command("gst-launch-1.0");
            mux.args(["-q", "splitmuxsrc", "name=source", "location=part-*.mkv"])
                .args(tokens("matroskamux name=out ! filesink"))
                .arg(path_property(temporary)?)
                .args(tokens(
                    "source. ! video/x-h264 ! queue ! h264parse ! out.video_0",
                ))
                .current_dir(&snapshot.0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if audio {
                mux.args(tokens(
                    "source. ! audio/mpeg ! queue ! aacparse ! out.audio_0",
                ));
            }
            wait_remux(&mut mux)?;
            if fs::metadata(temporary)?.len() == 0 {
                return Err("GStreamer replay is empty".into());
            }
            Ok(())
        })?;
        Ok(destination)
    }

    fn completed_parts(&self) -> Result<Vec<PathBuf>> {
        let mut parts = fs::read_dir(&self.parts.0)?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name();
                let number = name
                    .to_str()?
                    .strip_prefix("part-")?
                    .strip_suffix(".mkv")?
                    .parse::<u64>()
                    .ok()?;
                Some((number, entry.path()))
            })
            .collect::<Vec<_>>();
        parts.sort_unstable_by_key(|(number, _)| *number);
        // The sink closes this fragment before opening a new one. Never copy the latest.
        parts.pop();
        let mut recent = Vec::new();
        for (_, path) in parts.into_iter().rev().take(usize::from(self.count)) {
            recent.push(path);
        }
        if recent.is_empty() {
            return Err("Wait for the first replay fragment to finish".into());
        }
        recent.reverse();
        Ok(recent)
    }
}

fn wait_remux(command: &mut Command) -> Result<()> {
    let mut child = command.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err("GStreamer could not join the completed replay parts".into()),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result
                    .err()
                    .unwrap_or_else(|| {
                        io::Error::new(
                            ErrorKind::TimedOut,
                            "Timed out while joining the replay parts",
                        )
                    })
                    .into());
            }
        }
    }
}

fn tokens(description: &str) -> Vec<String> {
    description
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect()
}

fn path_property(path: &Path) -> Result<String> {
    let path = path.to_str().ok_or("GStreamer paths must be UTF-8")?;
    let value = path.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("location=\"{value}\""))
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(path: PathBuf) -> io::Result<Self> {
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
