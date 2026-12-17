use std::{
    fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const HTML: &[u8] = include_bytes!("../../../windows/watch.html");
const JS: &[u8] = include_bytes!("../../../windows/watch.js");
const CSS: &[u8] = include_bytes!("../../../windows/watch.css");
pub const SEGMENT_SECONDS: u16 = 1;
const MAX_FILE: u64 = 4 * 1024 * 1024;

pub struct Options {
    port: u16,
    token: String,
    pub game_audio: bool,
}

impl Options {
    pub fn from_env(port: u16, game_audio: bool) -> io::Result<Self> {
        let token = std::env::var("STREAM_SMASH_LINK_TOKEN").unwrap_or_default();
        if port == 0
            || token.len() != 64
            || !token
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Live link requires a valid port and a private session key",
            ));
        }
        Ok(Self {
            port,
            token,
            game_audio,
        })
    }
}

pub struct Live {
    dir: PathBuf,
    relative: String,
    thread: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
}

impl Live {
    pub fn start(root: &Path, name: &str, options: &Options) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, options.port))?;
        listener.set_nonblocking(true)?;
        let relative = format!(".{name}.live");
        let dir = root.join(&relative);
        fs::create_dir(&dir)?;
        let assets = dir.clone();
        let running = Arc::new(AtomicBool::new(true));
        let active = Arc::clone(&running);
        let path = Arc::new(format!("/watch/{}/", options.token));
        let clients = Arc::new(AtomicUsize::new(0));
        let thread = thread::spawn(move || {
            while active.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((socket, _)) => {
                        if clients.fetch_add(1, Ordering::AcqRel) >= 24 {
                            clients.fetch_sub(1, Ordering::AcqRel);
                            drop(socket);
                            continue;
                        }
                        let permit = Permit(Arc::clone(&clients));
                        let path = Arc::clone(&path);
                        let assets = assets.clone();
                        let active = Arc::clone(&active);
                        let _ = thread::Builder::new().spawn(move || {
                            let _permit = permit;
                            let _ = handle(socket, &path, &assets, &active);
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(15))
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            dir,
            relative,
            thread: Some(thread),
            running,
        })
    }

    pub fn output(&self, audio: bool) -> String {
        let select = if audio { "" } else { "select=v:" };
        let path = &self.relative;
        format!(
            "|[{select}f=hls:onfail=ignore:hls_time={SEGMENT_SECONDS}:hls_list_size=10:hls_delete_threshold=4:hls_segment_type=fmp4:hls_fmp4_init_filename=init.mp4:hls_flags=delete_segments+temp_file+independent_segments:hls_segment_filename={path}/seg%09d.m4s]{path}/live.m3u8"
        )
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct Permit(Arc<AtomicUsize>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn response(
    socket: &mut TcpStream,
    head: bool,
    status: &str,
    mime: &str,
    body: &[u8],
) -> io::Result<()> {
    respond(socket, head, status, mime, "", body)
}

fn respond(
    socket: &mut TcpStream,
    head: bool,
    status: &str,
    mime: &str,
    extra: &str,
    body: &[u8],
) -> io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: private, no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nX-Robots-Tag: noindex, nofollow\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; media-src 'self' blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\nConnection: close\r\n{extra}\r\n",
        body.len()
    );
    socket.write_all(header.as_bytes())?;
    if !head {
        socket.write_all(body)?;
    }
    socket.shutdown(Shutdown::Write)
}

fn segment(name: &str) -> bool {
    name.strip_prefix("seg")
        .and_then(|s| s.strip_suffix(".m4s"))
        .is_some_and(|n| (9..=12).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

fn byte_range(value: &str, len: usize) -> Option<(usize, usize)> {
    let (a, b) = value.strip_prefix("bytes=")?.split_once('-')?;
    if a.is_empty() {
        let tail = b.parse::<usize>().ok()?.min(len);
        return (tail > 0).then_some((len - tail, len - 1));
    }
    let start = a.parse::<usize>().ok()?;
    let end = if b.is_empty() {
        len - 1
    } else {
        b.parse::<usize>().ok()?.min(len - 1)
    };
    (start <= end).then_some((start, end))
}

fn handle(mut socket: TcpStream, prefix: &str, dir: &Path, running: &AtomicBool) -> io::Result<()> {
    // Winsock accept inherits the nonblocking listener mode. The client may
    // send its first HTTP bytes after accept, so explicitly restore blocking.
    socket.set_nonblocking(false)?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut bytes = [0u8; 8192];
    let mut len = 0;
    let deadline = Instant::now() + Duration::from_secs(2);
    while len < bytes.len() {
        if Instant::now() > deadline {
            return Ok(());
        }
        let read = socket.read(&mut bytes[len..])?;
        if read == 0 {
            return Ok(());
        }
        len += read;
        if bytes[..len].windows(4).any(|s| s == b"\r\n\r\n") {
            break;
        }
    }
    if !bytes[..len].windows(4).any(|s| s == b"\r\n\r\n") {
        return Ok(());
    }
    let Some(line) = bytes[..len]
        .split(|b| *b == b'\n')
        .next()
        .and_then(|l| std::str::from_utf8(l).ok())
    else {
        return Ok(());
    };
    let mut request = line.split_ascii_whitespace();
    let (Some(method), Some(url), Some(version)) = (request.next(), request.next(), request.next())
    else {
        return Ok(());
    };
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") || request.next().is_some() {
        return Ok(());
    }
    let head = method == "HEAD";
    let not_found = |socket: &mut TcpStream| {
        response(
            socket,
            head,
            "404 Not Found",
            "text/plain",
            b"Not available",
        )
    };
    if !running.load(Ordering::Acquire) || !matches!(method, "GET" | "HEAD") {
        return not_found(&mut socket);
    }
    let target = url.split('?').next().unwrap_or_default();
    let Some(asset) = target.strip_prefix(prefix) else {
        return not_found(&mut socket);
    };
    let (mime, static_body) = match asset {
        "" => ("text/html; charset=utf-8", Some(HTML)),
        "watch.js" => ("text/javascript; charset=utf-8", Some(JS)),
        "watch.css" => ("text/css; charset=utf-8", Some(CSS)),
        "live.m3u8" => ("application/vnd.apple.mpegurl", None),
        "init.mp4" => ("video/mp4", None),
        _ if segment(asset) => ("video/iso.segment", None),
        _ => return not_found(&mut socket),
    };
    if let Some(body) = static_body {
        return response(&mut socket, head, "200 OK", mime, body);
    }
    let path = dir.join(asset);
    let mut data = None;
    for attempt in 0..3 {
        let read = || -> io::Result<Vec<u8>> {
            let file = fs::File::open(&path)?;
            if !file.metadata()?.is_file() {
                return Err(io::Error::new(io::ErrorKind::NotFound, "Not a file"));
            }
            let mut body = Vec::new();
            file.take(MAX_FILE + 1).read_to_end(&mut body)?;
            Ok(body)
        };
        match read() {
            Ok(body) => {
                data = Some(body);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(_) if attempt < 2 => thread::sleep(Duration::from_millis(35)),
            Err(_) => break,
        }
    }
    let Some(body) = data else {
        return not_found(&mut socket);
    };
    if body.is_empty() || body.len() as u64 > MAX_FILE || !running.load(Ordering::Acquire) {
        return not_found(&mut socket);
    }
    if asset != "live.m3u8" {
        let range = std::str::from_utf8(&bytes[..len]).ok().and_then(|s| {
            s.lines()
                .skip(1)
                .take_while(|l| !l.is_empty())
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("range").then_some(value.trim())
                })
        });
        let len = body.len();
        if let Some(range) = range {
            if let Some((start, end)) = byte_range(range, len) {
                return respond(
                    &mut socket,
                    head,
                    "206 Partial Content",
                    mime,
                    &format!(
                        "Accept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{len}\r\n"
                    ),
                    &body[start..=end],
                );
            }
            return respond(
                &mut socket,
                head,
                "416 Range Not Satisfiable",
                mime,
                &format!("Accept-Ranges: bytes\r\nContent-Range: bytes */{len}\r\n"),
                b"",
            );
        }
        return respond(
            &mut socket,
            head,
            "200 OK",
            mime,
            "Accept-Ranges: bytes\r\n",
            &body,
        );
    }
    response(&mut socket, head, "200 OK", mime, &body)
}
