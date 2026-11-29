use std::{
    env,
    error::Error,
    path::PathBuf,
    process::{Command, Stdio},
    str::FromStr,
};

#[derive(Clone, Copy, Default)]
pub enum MediaBackend {
    #[default]
    Auto,
    Ffmpeg,
    Gstreamer,
}

impl FromStr for MediaBackend {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "auto" => Ok(Self::Auto),
            "ffmpeg" => Ok(Self::Ffmpeg),
            "gstreamer" | "gst" => Ok(Self::Gstreamer),
            _ => Err("Use auto, ffmpeg, or gstreamer as the media backend"),
        }
    }
}

impl MediaBackend {
    pub(crate) fn use_gstreamer(explicit: Option<Self>) -> Result<bool, Box<dyn Error>> {
        let backend = match explicit {
            Some(backend) => backend,
            None => match env::var("SMASH_MEDIA_BACKEND") {
                Ok(value) => value.parse()?,
                Err(env::VarError::NotPresent) => Self::Auto,
                Err(error) => return Err(error.into()),
            },
        };
        match backend {
            Self::Gstreamer => Ok(true),
            Self::Ffmpeg => Ok(false),
            Self::Auto => Ok(!crate::session::ffmpeg()
                .arg("-version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())),
        }
    }
}

fn tool(name: &str) -> Command {
    let option = match name {
        "gst-launch-1.0" => "SMASH_MEDIA_GST_LAUNCH",
        "gst-inspect-1.0" => "SMASH_MEDIA_GST_INSPECT",
        "gst-discoverer-1.0" => "SMASH_MEDIA_GST_DISCOVERER",
        "gst-device-monitor-1.0" => "SMASH_MEDIA_GST_DEVICE_MONITOR",
        "ges-launch-1.0" => "SMASH_MEDIA_GES_LAUNCH",
        _ => unreachable!("unknown GStreamer tool"),
    };
    let executable = env::var_os(option)
        .map(PathBuf::from)
        .or_else(|| {
            if !cfg!(windows) {
                return None;
            }
            let installed = ["LOCALAPPDATA", "ProgramFiles"]
                .into_iter()
                .filter_map(env::var_os)
                .map(PathBuf::from)
                .map(|base| base.join("Programs").join("gstreamer/1.0/msvc_x86_64"));
            env::var_os("GSTREAMER_1_0_ROOT_MSVC_X86_64")
                .into_iter()
                .map(PathBuf::from)
                .chain(installed)
                .chain(
                    env::var_os("ProgramFiles")
                        .map(|base| PathBuf::from(base).join("gstreamer/1.0/msvc_x86_64")),
                )
                .map(|root| root.join("bin").join(format!("{name}.exe")))
                .find(|executable| executable.is_file())
        })
        .unwrap_or_else(|| PathBuf::from(name));
    let mut command = Command::new(executable);
    command
        .env_remove("SMASH_MEDIA_RTMP_URL")
        .env_remove("STREAM_SMASH_RTMP_URL")
        .env_remove("FFREPORT");
    command
}

pub(crate) fn command(name: &str) -> Command {
    let mut command = tool(name);
    // Only load plugins from GStreamer's native modules. The separate registry
    // keeps this policy from changing another application's plugin cache.
    let modules = [
        "gstreamer",
        "gst-plugins-base",
        "gst-plugins-good",
        "gst-plugins-bad",
        "gst-plugins-ugly",
        "gst-editing-services",
    ];
    command.env(
        "GST_PLUGIN_LOADING_WHITELIST",
        modules.join(if cfg!(windows) { ";" } else { ":" }),
    );
    if let Some(registry) = native_registry() {
        command.env("GST_REGISTRY", registry);
    }
    command
}

fn native_registry() -> Option<PathBuf> {
    let root = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
    };
    let directory = root.unwrap_or_else(env::temp_dir).join("Stream Smash");
    std::fs::create_dir_all(&directory).ok()?;
    Some(directory.join(format!("gst-native-{}.bin", env::consts::ARCH)))
}

pub fn inspect(input: &std::path::Path) -> Result<(), Box<dyn Error>> {
    let output = command("gst-discoverer-1.0")
        .arg(std::path::absolute(input)?)
        .output()
        .map_err(|error| format!("Could not start gst-discoverer-1.0: {error}"))?;
    let information = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || !information.contains("Duration:") {
        return Err(format!(
            "GStreamer could not inspect the input.\n{information}{}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    print!("{information}");
    Ok(())
}

pub(crate) fn list_devices(names_only: bool) -> Result<(), Box<dyn Error>> {
    let output = command("gst-device-monitor-1.0")
        .args(["Video/Source", "Audio/Source"])
        .output()
        .map_err(|error| format!("Could not start gst-device-monitor-1.0: {error}"))?;
    let listing = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(format!(
            "GStreamer device listing failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    if !names_only {
        print!("{listing}");
        return Ok(());
    }
    for (kind, name) in parse_devices(&listing) {
        println!("{kind}\t{name}");
    }
    Ok(())
}

fn parse_devices(listing: &str) -> Vec<(&'static str, &str)> {
    let mut names = Vec::new();
    for item in listing.split("Device found:").skip(1) {
        let mut device = None;
        let mut class = None;
        let mut endpoint = None;
        for line in item.lines().map(str::trim) {
            if let Some((key, value)) = line.split_once(':') {
                match key.trim() {
                    "name" => device = Some(value.trim()),
                    "class" => class = Some(value.trim()),
                    _ => {}
                }
            }
            if let Some((key, value)) = line.split_once('=')
                && matches!(key.trim(), "device.id" | "device.api.id")
            {
                endpoint = Some(value.trim().trim_matches('"'));
            }
        }
        let (kind, name) = match (class, device, endpoint) {
            (Some("Video/Source"), Some(name), _) => ("video", name),
            (Some("Audio/Source"), _, Some(endpoint)) => ("audio", endpoint),
            _ => continue,
        };
        if !name.is_empty() && !name.contains(['\t', '\r', '\n']) && !names.contains(&(kind, name))
        {
            names.push((kind, name));
        }
    }
    if !names.iter().any(|(kind, _)| *kind == "audio") && cfg!(windows) {
        names.push(("audio", "default"));
    }
    names
}
