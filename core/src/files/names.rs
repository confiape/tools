//! File names that every system accepts.

/// Most file systems allow 255 bytes. The rest is for " (12)" and the extension.
const MAX_BYTES: usize = 200;

/// Name without its extension, and the extension without the point.
pub fn split(name: &str) -> (&str, &str) {
    name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).unwrap_or((name, ""))
}

pub fn stem(name: &str) -> &str {
    split(name).0
}

/// Extension in lower case.
pub fn extension(name: &str) -> String {
    split(name).1.to_lowercase()
}

/// What a system could run instead of showing: programs, scripts, and files that start them.
const PROGRAMS: &[&str] = &[
    "action", "apk", "apkm", "apks", "app", "appimage", "appinstaller", "application", "appref-ms", "appx", "appxbundle", "bash", "bat", "bin", "chm", "cmd", "com", "command", "cpl", "csh", "deb", "desktop", "diagcab", "dll",
    "exe", "fish", "flatpakref", "gadget", "hlp", "hta", "inf", "ins", "iqy", "isp", "jar", "jnlp", "js", "jse", "ksh", "library-ms", "lnk", "msc", "msh", "msh1", "msh2", "msi", "msix", "msixbundle", "msp", "mst", "ocx", "out",
    "pif", "pl", "ps1", "ps1xml", "ps2", "psc1", "psc2", "psd1", "psm1", "py", "pyc", "pyw", "pyz", "rb", "reg", "rgs", "rpm", "run", "scf", "scr", "sct", "search-ms", "settingcontent-ms", "sh", "shb", "shs", "slk", "snap",
    "sys", "theme", "themepack", "url", "vb", "vbe", "vbs", "vbscript", "webloc", "website", "workflow", "ws", "wsc", "wsf", "wsh", "xapk", "xbap", "xpi", "zsh",
];

/// Whether opening this file could run it, going by its name. The user has to do that alone.
pub fn is_program(name: &str) -> bool {
    // Windows does not see the points and spaces of the end.
    let name = name.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    name.rsplit_once('.').is_some_and(|(_, extension)| PROGRAMS.binary_search(&extension.trim().to_lowercase().as_str()).is_ok())
}

/// Device names that Windows reserves, with or without an extension.
pub fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let digit = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).and_then(|rest| rest.chars().next().filter(|c| rest.len() == c.len_utf8()));
            digit.is_some_and(|digit| matches!(digit, '1'..='9' | '¹' | '²' | '³'))
        }
    }
}

/// Why Windows does not accept a name, if it does not.
pub fn windows_problem(name: &str) -> Option<&'static str> {
    if name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) {
        Some("Windows no admite < > : \" / \\ | ? *")
    } else if name.chars().any(|c| (c as u32) < 32) {
        Some("tiene caracteres de control")
    } else if name.ends_with(['.', ' ']) {
        Some("Windows no admite un punto o un espacio al final")
    } else if is_reserved(name) {
        Some("es un nombre reservado de Windows")
    } else {
        None
    }
}

/// Turns any text into one valid name on this system. Everywhere it stays a
/// single name: it can never be a path, "." or "..".
pub fn clean(name: &str) -> String {
    clean_for(name, cfg!(any(windows, target_os = "android")))
}

/// Name for a file that comes from another device: one that every system
/// admits, and that is not hidden.
pub fn received(name: &str) -> String {
    let name = clean_for(name, true);
    if name.starts_with('.') || name.trim().is_empty() { format!("_{name}") } else { name }
}

fn clean_for(name: &str, strict: bool) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '/' | '\0' => '_',
            // They can hide the real extension.
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '_',
            c if strict && (matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*') || c.is_control()) => '_',
            c => c,
        })
        .collect();
    if strict {
        out.truncate(out.trim_end_matches(['.', ' ']).len());
        if is_reserved(&out) {
            out.insert(0, '_');
        }
    }
    if out.chars().all(|c| c == '.') {
        out = "_".into();
    }
    shorten(&out)
}

/// Cuts a long name before its extension.
fn shorten(name: &str) -> String {
    if name.len() <= MAX_BYTES {
        return name.to_owned();
    }
    let (stem, extension) = split(name);
    let extension = if extension.len() <= 16 { extension } else { "" };
    let mut end = MAX_BYTES - extension.len();
    let stem = if extension.is_empty() { name } else { stem };
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    if extension.is_empty() { stem[..end].to_owned() } else { format!("{}.{extension}", &stem[..end]) }
}

/// Name of a result: the one of the source with something after it.
pub fn derived(source: &str, suffix: &str, extension: &str) -> String {
    clean(&format!("{}{suffix}.{extension}", stem(source)))
}

/// Compares names as people order them: "2" before "10".
pub fn natural_order(a: &str, b: &str) -> std::cmp::Ordering {
    let (a_low, b_low) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a_low.as_str(), b_low.as_str());
    loop {
        let digits = |text: &str| text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (n, m) = (digits(x), digits(y));
        if n > 0 && m > 0 {
            let (left, right) = (x[..n].trim_start_matches('0'), y[..m].trim_start_matches('0'));
            let order = left.len().cmp(&right.len()).then_with(|| left.cmp(right));
            if order.is_ne() {
                return order;
            }
            (x, y) = (&x[n..], &y[m..]);
            continue;
        }
        match (x.chars().next(), y.chars().next()) {
            (Some(left), Some(right)) if left == right => (x, y) = (&x[left.len_utf8()..], &y[right.len_utf8()..]),
            (left, right) => return left.cmp(&right).then_with(|| a.cmp(b)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_received_name_is_safe_everywhere() {
        for (name, safe) in [
            ("../../etc/passwd", "_.._.._etc_passwd"),
            ("C:\\Windows\\x.dll", "C__Windows_x.dll"),
            (".bashrc", "_.bashrc"),
            ("..", "_"),
            ("", "_"),
            ("  ", "_"),
            ("con.txt", "_con.txt"),
            ("foto\u{202e}gpj.exe", "foto_gpj.exe"),
            ("a\u{1b}[31m\n.txt. ", "a_[31m_.txt"),
            ("año 1.txt", "año 1.txt"),
        ] {
            assert_eq!(received(name), safe, "{name:?}");
        }
        assert!(received(&"ñ".repeat(9000)).len() <= MAX_BYTES + 1);
    }

    #[test]
    fn tells_the_programs() {
        assert!(PROGRAMS.is_sorted());
        for name in ["a.exe", "Factura.pdf.EXE", "x.MSI", "a.bat", "a.cmd", "a.ps1", "a.lnk", "a.desktop", "a.sh", "a.AppImage", "a.apk", "a.exe. ", "a.jar", ".exe", "a.scr", "a.vbs", "a.url", "a. exe"] {
            assert!(is_program(name), "{name}");
        }
        for name in ["a.pdf", "a.exe.pdf", "exe", "a.mp4", "a.txt", "foto.jpg", "a.zip", "sh", "", ".", "a.html", "a.json", "a.shx"] {
            assert!(!is_program(name), "{name}");
        }
    }

    #[test]
    fn separates_the_extension() {
        assert_eq!(split("a.b.PDF"), ("a.b", "PDF"));
        assert_eq!((split(".env"), split("LEEME"), extension("a.JPG").as_str()), ((".env", ""), ("LEEME", ""), "jpg"));
        assert_eq!(derived("informe.final.pdf", " (unido)", "pdf"), "informe.final (unido).pdf");
    }

    #[test]
    fn knows_what_windows_rejects() {
        for name in ["CON", "nul.txt", "com1", "LPT9.a.b", "aux .txt", "COM¹", "a?", "a.", "a ", "a:b", "a\tb"] {
            assert!(windows_problem(name).is_some(), "{name}");
        }
        for name in ["CONTRATO", "com10", "COM", "nulo.txt", ".env", "año nuevo.txt", "COM0"] {
            assert_eq!(windows_problem(name), None, "{name}");
        }
    }

    #[test]
    fn cleans_names() {
        assert_eq!(clean_for("a/b\\c:d?.txt", true), "a_b_c_d_.txt");
        assert_eq!(clean_for("a/b\\c:d?.txt", false), "a_b\\c:d?.txt");
        for name in ["..", ".", "", "...", "/", "\0"] {
            for strict in [true, false] {
                let clean = clean_for(name, strict);
                assert!(!clean.is_empty() && clean != "." && clean != ".." && !clean.contains(['/', '\0']), "{name:?}: {clean:?}");
            }
        }
        assert_eq!(clean_for("con.txt ", true), "_con.txt");
        let long = clean_for(&format!("{}.jpeg", "ñ".repeat(300)), true);
        assert!(long.len() <= MAX_BYTES + 5 && long.ends_with("ñ.jpeg"));
        assert!(clean_for(&"a.b".repeat(200), false).len() <= MAX_BYTES + 1);
    }

    #[test]
    fn orders_numbers_by_value() {
        let mut names = vec!["foto 10.jpg", "Foto 2.jpg", "foto 1.jpg", "foto 02b.jpg", "a", "foto"];
        names.sort_by(|a, b| natural_order(a, b));
        assert_eq!(names, ["a", "foto", "foto 1.jpg", "Foto 2.jpg", "foto 02b.jpg", "foto 10.jpg"]);
    }
}
