use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};

pub enum Marker {
    Moment,
    Knockout,
    MatchEnd,
}

impl Marker {
    pub fn from_command(command: &str) -> Option<Self> {
        match command {
            "mark moment" => Some(Self::Moment),
            "mark knockout" => Some(Self::Knockout),
            "mark match-end" => Some(Self::MatchEnd),
            _ => None,
        }
    }
}

pub struct MarkerSheet {
    path: PathBuf,
    file: Option<File>,
    match_number: u64,
    count: u64,
}

impl MarkerSheet {
    pub fn new(recording: PathBuf) -> Self {
        Self {
            path: recording.with_extension("markers.csv"),
            file: None,
            match_number: 1,
            count: 0,
        }
    }

    pub fn add(&mut self, marker: Marker, media_us: u64) -> io::Result<()> {
        let (kind, label) = match marker {
            Marker::Moment => ("moment", "注目"),
            Marker::Knockout => ("knockout", "撃墜"),
            Marker::MatchEnd => ("match-end", "試合終了"),
        };
        let ms = media_us / 1000;
        let timecode = format!(
            "{:02}:{:02}:{:02}.{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        );
        if self.file.is_none() {
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&self.path)?;
            // Excel recognizes the Japanese labels when CSV starts with a UTF-8 BOM.
            file.write_all("\u{feff}番号,試合,タイムコード,経過秒,種類\r\n".as_bytes())?;
            self.file = Some(file);
        }
        let count = self.count + 1;
        let file = self.file.as_mut().expect("opened above");
        write!(
            file,
            "{count},{},{timecode},{}.{:03},{label}\r\n",
            self.match_number,
            ms / 1000,
            ms % 1000
        )?;
        file.flush()?;
        self.count = count;
        if matches!(marker, Marker::MatchEnd) {
            self.match_number += 1;
        }
        println!("Marker saved: {kind} {timecode} {count}");
        Ok(())
    }
}
