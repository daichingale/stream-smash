use std::{
    env, io,
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

struct Feed {
    port: u16,
    child: Arc<Mutex<Option<Child>>>,
    stop: Arc<AtomicBool>,
    pump: Option<thread::JoinHandle<()>>,
}

impl Feed {
    fn start(name: &str, args: &[String]) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let executable: PathBuf = env::current_exe()?.with_file_name(name);
        if !executable.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Missing {name}; extract the complete Windows bundle"),
            ));
        }
        let args = args.to_vec();
        let child = Arc::new(Mutex::new(None));
        let process = Arc::clone(&child);
        let stop = Arc::new(AtomicBool::new(false));
        let close = Arc::clone(&stop);
        let pump = thread::spawn(move || {
            while !close.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut sink, _)) => {
                        let _ = sink.set_nonblocking(false);
                        let _ = sink.set_write_timeout(Some(Duration::from_secs(3)));
                        let mut launch = Command::new(&executable);
                        #[cfg(windows)]
                        {
                            use std::os::windows::process::CommandExt;
                            launch.creation_flags(0x08000000);
                        }
                        let mut guard = process.lock().expect("native capture process");
                        if close.load(Ordering::Acquire) {
                            break;
                        }
                        match launch
                            .args(&args)
                            .env_remove("STREAM_SMASH_LINK_TOKEN")
                            .env_remove("STREAM_SMASH_RTMP_URL")
                            .env_remove("SMASH_MEDIA_RTMP_URL")
                            .stdin(Stdio::null())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::inherit())
                            .spawn()
                        {
                            Ok(mut capture) => {
                                let mut stdout =
                                    capture.stdout.take().expect("native capture stdout");
                                *guard = Some(capture);
                                drop(guard);
                                let _ = io::copy(&mut stdout, &mut sink);
                            }
                            Err(error) => {
                                eprintln!("Could not start the selected capture source: {error}")
                            }
                        }
                        break;
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(_) => break,
                }
            }
            close.store(true, Ordering::Release);
        });
        Ok(Self {
            port,
            child,
            stop,
            pump: Some(pump),
        })
    }

    fn endpoint(&self) -> String {
        format!("tcp://127.0.0.1:{}", self.port)
    }
    fn terminate(&self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(mut slot) = self.child.lock()
            && let Some(child) = slot.as_mut()
            && !matches!(child.try_wait(), Ok(Some(_)))
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.terminate();
        if let Some(pump) = self.pump.take() {
            let _ = pump.join();
        }
    }
}

pub struct Feeds {
    video: Feed,
    audio: Option<Feed>,
}

impl Feeds {
    pub fn start(
        hwnd: u64,
        pid: u32,
        output: (u16, u16),
        fps: u16,
        audio: bool,
    ) -> io::Result<Self> {
        if !cfg!(windows) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Window capture is available on Windows",
            ));
        }
        let video = Feed::start(
            "ss-window-capture.exe",
            &[
                hwnd.to_string(),
                pid.to_string(),
                output.0.to_string(),
                output.1.to_string(),
                fps.to_string(),
            ],
        )?;
        let audio = if audio {
            Some(Feed::start("ss-game-audio.exe", &[pid.to_string()])?)
        } else {
            None
        };
        Ok(Self { video, audio })
    }

    pub fn add_inputs(&self, command: &mut Command, size: (u16, u16), fps: u16) -> &'static str {
        let size = format!("{}x{}", size.0, size.1);
        command.args([
            "-thread_queue_size",
            "4",
            "-f",
            "rawvideo",
            "-pixel_format",
            "bgra",
            "-video_size",
            &size,
            "-framerate",
            &fps.to_string(),
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-rw_timeout",
            "5000000",
            "-i",
            &self.video.endpoint(),
        ]);
        if let Some(audio) = &self.audio {
            command.args([
                "-thread_queue_size",
                "64",
                "-f",
                "s16le",
                "-ar",
                "44100",
                "-ac",
                "2",
                "-probesize",
                "32",
                "-analyzeduration",
                "0",
                "-rw_timeout",
                "5000000",
                "-i",
                &audio.endpoint(),
            ]);
            "1:a:0"
        } else {
            "0:a:0?"
        }
    }

    pub fn stop_on_source_end(&self, done: &AtomicBool) {
        while !done.load(Ordering::Acquire) {
            if self.video.stop.load(Ordering::Acquire)
                || self
                    .audio
                    .as_ref()
                    .is_some_and(|audio| audio.stop.load(Ordering::Acquire))
            {
                // Keep audio scoped to the selected input, and never continue a
                // broadcast with an old image if the selected window disappears.
                self.video.terminate();
                if let Some(audio) = &self.audio {
                    audio.terminate();
                }
                break;
            }
            thread::sleep(Duration::from_millis(35));
        }
    }
}
