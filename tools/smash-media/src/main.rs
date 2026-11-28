use std::{env, error::Error, fs::File, process::ExitCode};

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
