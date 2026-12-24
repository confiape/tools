//! Environment for programs started from the app.

use std::ffi::{OsStr, OsString};

/// Removes what an AppImage adds. Its launcher points the library and plugin
/// paths at its own files, which breaks the system's programs.
pub fn clean(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
    let vars: Vec<_> = vars.collect();
    let appdir = vars.iter().find(|(name, _)| name == "APPDIR").and_then(|(_, value)| value.to_str());
    let Some(appdir) = appdir.map(|dir| dir.trim_end_matches('/').to_owned()).filter(|dir| !dir.is_empty()) else {
        return vars;
    };
    vars.into_iter()
        .filter(|(name, _)| !["APPDIR", "APPIMAGE", "ARGV0", "OWD"].iter().any(|added| name == added))
        .filter_map(|(name, value)| Some((name, without(&value, &appdir)?)))
        .collect()
}

/// Drops the entries of a list such as PATH that are inside `appdir`.
/// Returns `None` when nothing is left.
fn without(value: &OsStr, appdir: &str) -> Option<OsString> {
    let Some(text) = value.to_str().filter(|text| text.contains(appdir)) else { return Some(value.to_owned()) };
    let inside = |entry: &str| entry.strip_prefix(appdir).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    let kept: Vec<_> = text.split(':').filter(|entry| !entry.is_empty() && !inside(entry)).collect();
    (!kept.is_empty()).then(|| kept.join(":").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaned(vars: &[(&str, &str)]) -> Vec<(String, String)> {
        let text = |value: OsString| value.into_string().unwrap();
        clean(vars.iter().map(|(name, value)| (name.into(), value.into()))).into_iter().map(|(name, value)| (text(name), text(value))).collect()
    }

    #[test]
    fn removes_only_what_the_appimage_added() {
        let vars = [
            ("APPDIR", "/tmp/.mount_Tools1"),
            ("APPIMAGE", "/home/ana/Tools.AppImage"),
            ("LD_LIBRARY_PATH", "/tmp/.mount_Tools1/usr/lib:/tmp/.mount_Tools1/lib"),
            ("GTK_PATH", "/tmp/.mount_Tools1//usr/lib/gtk-3.0"),
            ("PATH", "/tmp/.mount_Tools1/usr/bin:/usr/local/bin:/usr/bin"),
            ("XDG_DATA_DIRS", "/tmp/.mount_Tools10/share:/usr/share"),
            ("HOME", "/home/ana"),
        ];
        let expected = [("PATH", "/usr/local/bin:/usr/bin"), ("XDG_DATA_DIRS", "/tmp/.mount_Tools10/share:/usr/share"), ("HOME", "/home/ana")];
        assert_eq!(cleaned(&vars), expected.map(|(name, value)| (name.to_owned(), value.to_owned())));
    }

    #[test]
    fn leaves_a_normal_installation_alone() {
        let vars = [("LD_LIBRARY_PATH", "/opt/lib"), ("PATH", "/usr/bin")];
        assert_eq!(cleaned(&vars), vars.map(|(name, value)| (name.to_owned(), value.to_owned())));
    }
}
