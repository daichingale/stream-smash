use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

use crate::{convert::write_new, gst, gst_convert, shorts::select_candidates};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Copy)]
struct Video {
    duration: f64,
    width: u32,
    height: u32,
    pixel_aspect: f64,
}

pub(crate) fn export(sources: &[PathBuf], output: &Path) -> Result<()> {
    if sources.is_empty() || sources.len() > 30 {
        return Err("Select between 1 and 30 recordings".into());
    }
    if !output
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
        || output.symlink_metadata().is_ok()
    {
        return Err("Select a new .mp4 output path".into());
    }

    let videos = RefCell::new(HashMap::new());
    let read_video = |path: &Path| -> Result<Video> {
        if let Some(&video) = videos.borrow().get(path) {
            return Ok(video);
        }
        let video = discover_video(path)?;
        videos.borrow_mut().insert(path.to_path_buf(), video);
        Ok(video)
    };
    let mut per_source = Vec::new();
    let mut seen = HashSet::new();
    for source in sources {
        let file = source.canonicalize()?;
        if seen.insert(file.clone()) {
            per_source.push(select_candidates(&file, |path| {
                Ok(read_video(path)?.duration)
            })?);
        }
    }

    let mut total: f64 = 0.0;
    let mut clips = 0;
    let mut timeline = Vec::new();
    for index in 0..8 {
        for group in &per_source {
            let Some((file, start, seconds)) = group.get(index) else {
                continue;
            };
            let duration = seconds.min(54.0 - total);
            if duration < 0.3 {
                continue;
            }
            let video = read_video(file)?;
            let (width, height) = fit(video);
            timeline.extend([
                "+clip".to_string(),
                gst_convert::file_uri(file)?,
                format!("inpoint={start:.9}"),
                format!("duration={duration:.9}"),
                format!("start={total:.9}"),
                "set-width".to_string(),
                width.to_string(),
                "set-height".to_string(),
                height.to_string(),
                "set-posx".to_string(),
                ((720 - width) / 2).to_string(),
                "set-posy".to_string(),
                ((1280 - height) / 2).to_string(),
            ]);
            total += duration;
            clips += 1;
        }
    }
    if clips == 0 {
        return Err("No match markers or saved highlights were found for these recordings".into());
    }
    println!("Short: {clips} clips, {total:.1} seconds");
    write_new(output, "mp4", |temporary| {
        let report = gst::command("ges-launch-1.0")
            .args([
                "--no-interactive",
                "-v",
                "fakesink",
                "-a",
                "fakesink",
                "--video-caps=video/x-raw,format=I420,width=720,height=1280,framerate=30/1,pixel-aspect-ratio=1/1",
                "--audio-caps=audio/x-raw,format=S16LE,rate=48000,channels=2",
                "-f",
                concat!(
                    "mp4mux|element-properties,faststart=true:",
                    "x264enc|element-properties,speed-preset=veryfast,pass=qual,quantizer=22,vbv-buf-capacity=0,threads=4,rc-lookahead=6:",
                    "voaacenc|element-properties,bitrate=160000"
                ),
                "-o",
                &gst_convert::file_uri(temporary)?,
            ])
            .args(&timeline)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("Could not start GStreamer Editing Services: {error}"))?;
        if !report.status.success() || fs::metadata(temporary).map_or(0, |file| file.len()) == 0 {
            let stdout = String::from_utf8_lossy(&report.stdout);
            let stderr = String::from_utf8_lossy(&report.stderr);
            return Err(format!(
                "Short export failed ({}): {stderr}\n{stdout}",
                report.status
            )
            .into());
        }
        Ok(())
    })?;
    println!("Short saved: {}", std::path::absolute(output)?.display());
    Ok(())
}

fn discover_video(path: &Path) -> Result<Video> {
    let report = gst_convert::discover(&gst_convert::file_uri(path)?)?;
    if report.lines().any(|line| line.trim() == "Missing plugins") {
        return Err(format!(
            "GStreamer cannot decode all tracks of {}\n{}",
            path.display(),
            report.trim()
        )
        .into());
    }
    let mut duration = None;
    let mut width = None;
    let mut height = None;
    let mut pixel_aspect = 1.0;
    let mut first_video = false;
    for line in report.lines().map(str::trim) {
        if let Some(value) = line.strip_prefix("Duration: ") {
            duration = parse_time(value);
        } else if line.starts_with("video #") || line.starts_with("video: video/") {
            if first_video {
                break;
            }
            first_video = true;
        } else if first_video {
            if let Some(value) = line.strip_prefix("Width: ") {
                width = value.parse::<u32>().ok().filter(|width| *width > 0);
            } else if let Some(value) = line.strip_prefix("Height: ") {
                height = value.parse::<u32>().ok().filter(|height| *height > 0);
            } else if let Some(value) = line.strip_prefix("Pixel aspect ratio: ") {
                let ratio = value.split_once('/').and_then(|(num, den)| {
                    Some(f64::from(num.parse::<u32>().ok()?) / f64::from(den.parse::<u32>().ok()?))
                });
                pixel_aspect = ratio
                    .filter(|number| number.is_finite() && *number > 0.0)
                    .unwrap_or(1.0);
            }
        }
    }
    match (duration, width, height) {
        (Some(duration), Some(width), Some(height)) => Ok(Video {
            duration,
            width,
            height,
            pixel_aspect,
        }),
        _ => Err(format!(
            "GStreamer could not read video dimensions and duration for {}\n{}",
            path.display(),
            report.trim()
        )
        .into()),
    }
}

fn parse_time(value: &str) -> Option<f64> {
    let (hours, rest) = value.split_once(':')?;
    let (minutes, seconds) = rest.split_once(':')?;
    let total = hours.parse::<f64>().ok()? * 3600.0
        + minutes.parse::<f64>().ok()? * 60.0
        + seconds.parse::<f64>().ok()?;
    (total.is_finite() && total > 0.0).then_some(total)
}

fn fit(video: Video) -> (u32, u32) {
    let aspect = f64::from(video.width) * video.pixel_aspect / f64::from(video.height);
    let even = |value: f64| ((value / 2.0).round() as u32 * 2).max(2);
    if aspect >= 720.0 / 1280.0 {
        (720, even(720.0 / aspect))
    } else {
        (even(1280.0 * aspect), 1280)
    }
}
