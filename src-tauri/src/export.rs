//! Turns a transcript into the text of a file.

use serde::Deserialize;

use crate::storage::{Mode, Segment, Track};

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Markdown,
    Text,
}

/// The meeting as a document. `date` is written as given.
pub fn render(title: &str, date: &str, mode: Mode, segments: &[Segment], format: Format) -> String {
    let markdown = format == Format::Markdown;
    let title = one_line(title);
    let mut text = if markdown {
        format!("# {title}\n\n{date}\n\n")
    } else {
        format!("{title}\n{date}\n\n")
    };
    for segment in segments {
        let time = clock(segment.start);
        // Only an online meeting has two sides to tell apart.
        let speaker = match (mode, segment.track) {
            (Mode::InPerson, _) => None,
            (Mode::Online, Track::System) => Some("컴퓨터 소리"),
            (Mode::Online, Track::Mic) => Some("내 마이크"),
        };
        let line = match (markdown, speaker) {
            (true, Some(speaker)) => format!("- [{time}] **{speaker}** {}\n", segment.text),
            (true, None) => format!("- [{time}] {}\n", segment.text),
            (false, Some(speaker)) => format!("[{time}] {speaker}: {}\n", segment.text),
            (false, None) => format!("[{time}] {}\n", segment.text),
        };
        text.push_str(&line);
    }
    text
}

/// A name to offer for the file, without characters that a path gives a meaning to.
pub fn file_name(title: &str, format: Format) -> String {
    /// Bytes, which leaves room for the extension in the 255 a file system allows.
    const LONGEST: usize = 200;
    let mut name: String = one_line(title)
        .chars()
        .map(|c| if "/\\:".contains(c) { '-' } else { c })
        .collect();
    while name.len() > LONGEST {
        name.pop();
    }
    // A leading dot would hide the file.
    let name = name.trim_matches(|c: char| c == '.' || c == ' ');
    let name = if name.is_empty() { "회의" } else { name };
    match format {
        Format::Markdown => format!("{name}.md"),
        Format::Text => format!("{name}.txt"),
    }
}

fn one_line(text: &str) -> String {
    text.split(|c: char| c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}
