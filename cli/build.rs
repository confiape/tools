fn main() {
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        let version = env!("CARGO_PKG_VERSION");
        let macros = [
            format!("VERSION_TEXT=\"{version}\""),
            format!("VERSION_NUMBERS={},0", version.replace('.', ",")),
            "NAME_TEXT=\"tools\"".into(),
            "FILE_TEXT=\"tools.exe\"".into(),
            "DESCRIPTION_TEXT=\"Tools Slint para la terminal\"".into(),
        ];
        embed_resource::compile("../packaging/windows.rc", &macros).manifest_required().expect("the icon and version compile");
        println!("cargo:rerun-if-changed=../packaging");
    }
}
