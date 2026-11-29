use crate::session::ffmpeg;
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Candidate {
    file: PathBuf,
    start: f64,
    seconds: f64,
    audio: bool,
}

pub fn export(sources: &[PathBuf], output: &Path) -> Result<()> {
    if sources.is_empty() || sources.len() > 30 {
        return Err("Select between 1 and 30 recordings".into());
    }
    if !output
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
        || output.exists()
    {
        return Err("Select a new .mp4 output path".into());
    }
    let output = std::path::absolute(output)?;
    let mut per_source = Vec::new();
    let mut seen = Vec::new();
    let mut candidates = Vec::new();
    for source in sources {
        let file = source.canonicalize()?;
        if seen.contains(&file) {
            continue;
        }
        seen.push(file.clone());
        per_source.push(select_candidates(&file, duration)?);
    }
    // Round-robin by input file, so a long recording cannot take every slot.
    let mut total = 0.0;
    for index in 0..8 {
        for group in &mut per_source {
            if index >= group.len() || total >= 54.0 {
                continue;
            }
            let (file, start, seconds) = &group[index];
            let duration = seconds.min(54.0 - total);
            if duration < 0.3 {
                continue;
            }
            let audio = probe(
                file,
                &["-select_streams", "a:0", "-show_entries", "stream=index"],
            )?
            .trim()
            .parse::<u32>()
            .is_ok();
            candidates.push(Candidate {
                file: file.clone(),
                start: *start,
                seconds: duration,
                audio,
            });
            total += duration;
        }
    }
    if candidates.is_empty() {
        return Err("No match markers or saved highlights were found for these recordings".into());
    }
    println!("Short: {} clips, {:.1} seconds", candidates.len(), total);
    let temporary = output.with_extension(format!("{}.partial.mp4", std::process::id()));
    let mut command = ffmpeg();
    command.args([
        "-hide_banner",
        "-loglevel",
        "warning",
        "-nostats",
        "-n",
        "-filter_complex_threads",
        "2",
    ]);
    let mut graph = String::new();
    let mut segments = String::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let start = format!("{:.3}", candidate.start);
        let duration = format!("{:.3}", candidate.seconds);
        command
            .args(["-threads", "2", "-ss", &start, "-t", &duration, "-i"])
            .arg(&candidate.file);
        graph.push_str(&format!("[{index}:v:0]fps=30,scale=720:1280:force_original_aspect_ratio=decrease:force_divisible_by=2,pad=720:1280:(ow-iw)/2:(oh-ih)/2:color=0x141b28,setsar=1,setpts=PTS-STARTPTS[v{index}];"));
        if candidate.audio {
            graph.push_str(&format!("[{index}:a:0]aresample=48000,aformat=channel_layouts=stereo,asetpts=PTS-STARTPTS,apad,atrim=duration={duration}[a{index}];"));
        } else {
            graph.push_str(&format!(
                "anullsrc=r=48000:cl=stereo,atrim=duration={duration}[a{index}];"
            ));
        }
        segments.push_str(&format!("[v{index}][a{index}]"));
    }
    graph.push_str(&format!(
        "{segments}concat=n={}:v=1:a=1[v][a]",
        candidates.len()
    ));
    let status = command
        .args([
            "-filter_complex",
            &graph,
            "-map",
            "[v]",
            "-map",
            "[a]",
            "-r",
            "30",
            "-fps_mode",
            "cfr",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "22",
            "-pix_fmt",
            "yuv420p",
            "-threads",
            "4",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "+faststart",
        ])
        .arg(&temporary)
        .stdin(Stdio::null())
        .status()?;
    let finalized = if status.success() && !output.exists() {
        fs::rename(&temporary, &output).map_err(|e| e.to_string())
    } else {
        Err(format!("Short export did not complete: {status}"))
    };
    if let Err(error) = finalized {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    println!("Short saved: {}", output.display());
    Ok(())
}

pub(crate) fn select_candidates(
    file: &Path,
    duration: impl Fn(&Path) -> Result<f64>,
) -> Result<Vec<(PathBuf, f64, f64)>> {
    let mut candidates = Vec::new();
    let sheet = file.with_extension("markers.csv");
    if sheet.exists() {
        let video_duration = duration(file)?;
        let mut groups = std::collections::BTreeMap::<u64, (u8, f64)>::new();
        for line in fs::read_to_string(sheet)?.lines().skip(1) {
            let fields: Vec<_> = line.split(',').collect();
            if fields.len() != 5 {
                continue;
            }
            let (Ok(round), Ok(time)) = (fields[1].parse::<u64>(), fields[3].parse::<f64>()) else {
                continue;
            };
            if !time.is_finite() || !(0.0..=video_duration + 0.1).contains(&time) {
                continue;
            }
            let rank = match fields[4] {
                "撃墜" => 3,
                "試合終了" => 2,
                "注目" => 1,
                _ => continue,
            };
            if groups.get(&round).is_none_or(|(old, _)| rank >= *old) {
                groups.insert(round, (rank, time));
            }
        }
        let mut previous_end = 0.0f64;
        for (_, time) in groups.values() {
            let start = (time - 4.0).max(previous_end);
            let end = (time + 2.0).min(video_duration);
            if end - start >= 0.3 {
                candidates.push((file.to_path_buf(), start, end - start));
                previous_end = end;
            }
            if candidates.len() == 8 {
                break;
            }
        }
    }
    if candidates.is_empty() {
        let stem = file
            .file_stem()
            .and_then(|value| value.to_str())
            .ok_or("Invalid recording name")?;
        let prefix = format!("{stem}-Highlight-");
        let mut clips = fs::read_dir(file.parent().ok_or("Cannot find the recording folder")?)?
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .filter(|clip| {
                clip.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.strip_prefix(&prefix)
                            .and_then(|tail| tail.strip_suffix(".mkv"))
                            .is_some_and(|tail| {
                                let digits = tail.strip_suffix("-Audio").unwrap_or(tail);
                                !digits.is_empty()
                                    && digits.bytes().all(|byte| byte.is_ascii_digit())
                            })
                    })
            })
            .collect::<Vec<_>>();
        clips.sort();
        for clip in clips.into_iter().take(8) {
            let length = duration(&clip)?;
            candidates.push((clip, (length - 6.0).max(0.0), length.min(6.0)));
        }
    }
    Ok(candidates)
}

fn duration(path: &Path) -> Result<f64> {
    let seconds = probe(path, &["-show_entries", "format=duration"])?
        .trim()
        .parse::<f64>()?;
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err("Unable to read recording duration".into());
    }
    Ok(seconds)
}

fn probe(path: &Path, arguments: &[&str]) -> Result<String> {
    let result = crate::Backend::Ffprobe
        .managed_command("STREAM_SMASH_FFPROBE")
        .args(["-v", "error"])
        .args(arguments)
        .args(["-of", "default=noprint_wrappers=1:nokey=1"])
        .arg(path)
        .output()
        .map_err(|error| format!("Could not start FFprobe: {error}"))?;
    if !result.status.success() {
        return Err(format!("FFprobe could not read {}", path.display()).into());
    }
    Ok(String::from_utf8(result.stdout)?)
}
