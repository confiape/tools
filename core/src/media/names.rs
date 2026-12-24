//! File names from video titles.

/// Most file systems allow 255 bytes. The rest is for the extension and " (12)".
const MAX_BYTES: usize = 180;

/// Extensions a finished download may have. A site must not be able to leave a
/// program or a script in Downloads.
const EXTENSIONS: [&str; 19] = [
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "flv", "3gp", "ts", "mp3", "m4a", "mka", "aac", "ogg", "oga", "opus", "wav", "flac", "weba",
];

pub fn is_media_extension(extension: &str) -> bool {
    EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
}

/// Turns a title into a name that is valid on Linux, Windows and Android.
pub fn file_name(title: &str, extension: &str) -> String {
    let mut name = String::with_capacity(title.len());
    for char in title.chars() {
        let char = match char {
            '/' | '\\' | '|' | ':' => '-',
            '"' => '\'',
            '<' | '>' | '*' | '?' => continue,
            char if char.is_whitespace() => ' ',
            // Direction marks can make "gpj.exe" look like "exe.jpg".
            char if char.is_control() || matches!(char, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}') => continue,
            char => char,
        };
        if !(char == ' ' && name.ends_with(' ')) {
            name.push(char);
        }
    }

    let mut end = name.len().min(MAX_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    // Leading dots hide the file on Linux. Windows drops trailing dots and spaces.
    let name = name[..end].trim_start_matches([' ', '.']).trim_end_matches([' ', '.']);
    let name = if name.is_empty() { "video" } else { name };
    let prefix = if is_reserved(name) { "_" } else { "" };
    format!("{prefix}{name}.{}", extension.to_ascii_lowercase())
}

/// Device names that Windows reserves, with or without an extension.
fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => true,
        _ => {
            let digit = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
            digit.is_some_and(|digit| digit.len() == 1 && matches!(digit.as_bytes()[0], b'1'..=b'9'))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_ordinary_titles() {
        assert_eq!(file_name("Canción nº 1 (en vivo) [4K] 日本 🎬", "MP4"), "Canción nº 1 (en vivo) [4K] 日本 🎬.mp4");
    }

    #[test]
    fn replaces_what_some_system_rejects() {
        assert_eq!(file_name("a/b\\c: \"d\" <e>|f*?\n g", "mp3"), "a-b-c- 'd' e-f g.mp3");
        assert_eq!(file_name("../../etc/passwd", "mp4"), "-..-etc-passwd.mp4");
        assert_eq!(file_name("fin...  ", "mp4"), "fin.mp4");
        assert_eq!(file_name("foto\u{202e}gpj.exe", "mp4"), "fotogpj.exe.mp4");
    }

    #[test]
    fn never_returns_an_empty_or_reserved_name() {
        assert_eq!(file_name("???", "mp4"), "video.mp4");
        assert_eq!(file_name("..", "mp4"), "video.mp4");
        assert_eq!(file_name("con", "mp4"), "_con.mp4");
        assert_eq!(file_name("COM1.final", "mp4"), "_COM1.final.mp4");
        assert_eq!(file_name("Company", "mp4"), "Company.mp4");
    }

    #[test]
    fn cuts_long_titles_between_characters() {
        let name = file_name(&"ñ日".repeat(200), "webm");
        assert!(name.len() <= MAX_BYTES + 5);
        assert!(name.ends_with(".webm"));
    }

    #[test]
    fn allows_only_media_files() {
        assert!(is_media_extension("MP4"));
        for extension in ["exe", "html", "sh", "desktop", "lnk", "part", ""] {
            assert!(!is_media_extension(extension), "{extension}");
        }
    }
}
