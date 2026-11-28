use std::{env, process::ExitCode};

fn main() -> ExitCode {
    match smash_media::capture_cli::run("stream-smash", env::args().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Stream Smash: {error}");
            ExitCode::FAILURE
        }
    }
}
