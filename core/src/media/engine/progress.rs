//! Reads the text the crate writes while it downloads, which has the format of yt-dlp.

use std::io::{self, Write};

use super::super::{Progress, Stage};

pub struct Reader<'a> {
    report: &'a dyn Fn(Progress),
    stage: Stage,
    files: u32,
    line: Vec<u8>,
}

impl<'a> Reader<'a> {
    pub fn new(stage: Stage, report: &'a dyn Fn(Progress)) -> Self {
        Reader { report, stage, files: 0, line: Vec::new() }
    }

    fn line(&mut self, line: &str) {
        if line.starts_with("[download] Destination:") {
            self.files += 1;
            // After the video comes its sound.
            if self.files == 2 {
                self.stage = Stage::Audio;
            }
            (self.report)(Progress::stage(self.stage));
        } else if line.starts_with("[Merger]") {
            (self.report)(Progress::stage(Stage::Merging));
        } else if let Some(progress) = parse(line, self.stage) {
            (self.report)(progress);
        }
    }
}

impl Write for Reader<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for &byte in bytes {
            if byte == b'\n' || byte == b'\r' {
                let line = std::mem::take(&mut self.line);
                self.line(String::from_utf8_lossy(&line).trim());
            } else {
                self.line.push(byte);
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `[download]  45.3% of ~  12.30MiB at    1.20MiB/s ETA 00:10 (frag 5/20)`, or
/// `[download]  12.30MiB at    1.20MiB/s (00:00:10)` when the size is unknown.
fn parse(line: &str, stage: Stage) -> Option<Progress> {
    let text = line.strip_prefix("[download]")?.replace('~', " ");
    let words: Vec<&str> = text.split_whitespace().collect();
    let after = |name: &str| words.iter().position(|word| *word == name).and_then(|index| words.get(index + 1)).copied();
    let first = words.first()?;

    let (downloaded, total) = match first.strip_suffix('%') {
        Some(percent) => {
            let total = size(after("of")?)?;
            (total * percent.parse::<f64>().ok()? / 100.0, Some(total))
        }
        None => (size(first)?, None),
    };
    Some(Progress {
        stage,
        downloaded: Some(downloaded as u64),
        total: total.map(|total| total as u64),
        speed: after("at").and_then(|speed| size(speed.strip_suffix("/s")?)),
        eta: after("ETA").and_then(seconds),
    })
}

/// "12.30MiB" in bytes.
fn size(text: &str) -> Option<f64> {
    let number = text.strip_suffix('B')?;
    let (number, prefix) = match number.strip_suffix('i') {
        Some(rest) => rest.split_at_checked(rest.len().checked_sub(1)?)?,
        None => (number, ""),
    };
    let power = ["", "K", "M", "G", "T"].iter().position(|unit| *unit == prefix)?;
    Some(number.parse::<f64>().ok()? * 1024_f64.powi(power as i32))
}

/// "01:02:05" in seconds.
fn seconds(text: &str) -> Option<f64> {
    text.split(':').try_fold(0.0, |total, part| Some(total * 60.0 + f64::from(part.parse::<u32>().ok()?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use telluride::download::progress::{render_downloading, Snapshot};

    #[test]
    fn understands_what_the_crate_writes() {
        let snapshot = Snapshot { downloaded: 5_842_600, total: Some(12_897_485), speed: Some(1_258_291.2), eta: Some(70), ..Snapshot::default() };
        let progress = parse(&render_downloading(&snapshot), Stage::Video).unwrap();
        assert_eq!(progress.stage, Stage::Video);
        assert!(progress.total.unwrap().abs_diff(12_897_485) < 10_000);
        assert!(progress.downloaded.unwrap().abs_diff(5_842_600) < 10_000);
        assert_eq!((progress.speed, progress.eta), (Some(1.2 * 1024.0 * 1024.0), Some(70.0)));

        let unknown = render_downloading(&Snapshot { total: None, eta: None, ..snapshot });
        let progress = parse(&unknown, Stage::Media).unwrap();
        assert_eq!((progress.total, progress.eta), (None, None));
        assert!(progress.downloaded.unwrap().abs_diff(5_842_600) < 10_000);
    }

    #[test]
    fn ignores_other_lines() {
        for line in ["", "[download]", "[download] Got error: read error. Retrying (1/5)...", "WARNING: x", "[download] 100% of", "[download] é% of 1MiB", "[download] iB at"] {
            assert_eq!(parse(line, Stage::Media), None, "{line}");
        }
    }

    #[test]
    fn follows_the_stages() {
        let stages = RefCell::new(Vec::new());
        let report = |progress: Progress| stages.borrow_mut().push((progress.stage, progress.downloaded));
        let mut reader = Reader::new(Stage::Video, &report);
        for text in ["[download] Destina", "tion: a.f1.mp4\n", "[download]  50.0% of   2.00KiB at 1.00KiB/s ETA 00:01\r\n", "[download] Destination: a.f2.m4a\n[Merger] Merging formats into \"a\"\n"] {
            reader.write_all(text.as_bytes()).unwrap();
        }
        assert_eq!(*stages.borrow(), [(Stage::Video, None), (Stage::Video, Some(1024)), (Stage::Audio, None), (Stage::Merging, None)]);
    }
}
