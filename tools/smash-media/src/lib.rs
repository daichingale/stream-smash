mod avi;
pub mod capture_cli;
pub mod convert;
mod gst;
mod gst_capture;
mod gst_convert;
mod gst_highlight;
mod gst_shorts;
mod highlight;
pub mod interpolate;
mod live_link;
mod markers;
mod session;
mod shorts;
mod stream;
mod video;
mod wav;
mod window_input;

pub use gst::{MediaBackend, inspect};
pub use wav::{WaveFormat, WaveInfo, inspect_wave};

use std::{env, process::Command};

#[derive(Clone, Copy)]
pub enum Backend {
    Ffmpeg,
    Ffprobe,
}

impl Backend {
    /// Build a direct child process so callers can manage pipes and cancellation.
    pub fn command(self, caller_override: Option<&str>) -> Command {
        let (default, variable) = match self {
            Self::Ffmpeg => ("ffmpeg", "SMASH_MEDIA_FFMPEG"),
            Self::Ffprobe => ("ffprobe", "SMASH_MEDIA_FFPROBE"),
        };
        Command::new(
            caller_override
                .and_then(env::var_os)
                .or_else(|| env::var_os(variable))
                .unwrap_or_else(|| default.into()),
        )
    }

    fn managed_command(self, caller_override: &str) -> Command {
        let mut command = self.command(Some(caller_override));
        command
            .env_remove("SMASH_MEDIA_RTMP_URL")
            .env_remove("STREAM_SMASH_RTMP_URL")
            .env_remove("STREAM_SMASH_LINK_TOKEN")
            .env_remove("FFREPORT");
        command
    }
}
