use std::{env, error::Error, ffi::OsString, fs::File, path::PathBuf, process::ExitCode};

use smash_media::{Backend, inspect_wave};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Smash Media: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let action = args.next();
    let action = match action.as_deref() {
        None => "--help",
        Some(action) => action.to_str().ok_or("Command name must be UTF-8")?,
    };
    match action {
        "devices" | "record" | "stream" | "preview" | "short" => {
            let args = args
                .map(|arg| {
                    arg.into_string()
                        .map_err(|_| "Capture arguments must be UTF-8")
                })
                .collect::<Result<Vec<_>, _>>()?;
            smash_media::capture_cli::run("smash-media", std::iter::once(action.into()).chain(args))
        }
        "convert" => convert(args),
        "trim-wave" => {
            let usage = "Use smash-media trim-wave INPUT.wav OUTPUT.wav START_FRAME END_FRAME";
            let values: Vec<_> = args.collect();
            let [input, output, start, end] = values.as_slice() else {
                return Err(usage.into());
            };
            smash_media::convert::trim_wave(
                input.as_ref(),
                output.as_ref(),
                start.to_str().ok_or(usage)?.parse()?,
                end.to_str().ok_or(usage)?.parse()?,
            )
        }
        "ffmpeg" => run_backend(Backend::Ffmpeg, args),
        "ffprobe" => run_backend(Backend::Ffprobe, args),
        "info" => {
            let path = args.next().ok_or("Use smash-media info INPUT.wav")?;
            if args.next().is_some() {
                return Err("Use smash-media info INPUT.wav".into());
            }
            let info = inspect_wave(File::open(path)?)?;
            println!(
                "WAVE ({}) | {} channels | {} Hz | {} bits | {} samples/channel | {:.6} s",
                info.format,
                info.channels,
                info.sample_rate,
                info.bits_per_sample,
                info.frames,
                info.duration_seconds()
            );
            Ok(())
        }
        "--version" | "-V" => {
            println!("Smash Media {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "--help" | "-h" => {
            print_help();
            Ok(())
        }
        _ => Err("Unknown command. See smash-media --help.".into()),
    }
}

fn print_help() {
    println!(
        "Smash Media {}\n\n  smash-media info INPUT.wav       Inspect a PCM or float WAV natively\n  smash-media ffmpeg ARGS...       Use the FFmpeg compatibility backend\n  smash-media ffprobe ARGS...      Use the FFprobe compatibility backend",
        env!("CARGO_PKG_VERSION")
    );
    println!(
        "\n  smash-media convert INPUT OUTPUT [--copy]   Convert to MP4/MKV/WebM/M4A/WAV\n  smash-media convert INPUT.y4m OUTPUT.avi    Lossless Rust YUV video remux (also reads -)\n  smash-media trim-wave IN.wav OUT.wav START END   Lossless WAV trim by sample frames\n"
    );
    smash_media::capture_cli::print_help("smash-media");
}

fn convert(mut args: impl Iterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let usage = "Use smash-media convert INPUT OUTPUT [--copy]";
    let input = PathBuf::from(args.next().ok_or(usage)?);
    let output = PathBuf::from(args.next().ok_or(usage)?);
    let copy_streams = match args.next() {
        None => false,
        Some(flag) if flag == "--copy" && args.next().is_none() => true,
        _ => return Err(usage.into()),
    };
    smash_media::convert::run(&input, &output, copy_streams)
}

fn run_backend(
    backend: Backend,
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<(), Box<dyn Error>> {
    let mut command = backend.command(None);
    command.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
    #[cfg(not(unix))]
    {
        let status = command.status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
}
