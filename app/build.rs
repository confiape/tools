fn main() {
    let config = slint_build::CompilerConfiguration::new().with_edition((1, 19)).with_style("fluent".into());
    slint_build::compile_with_config("ui/main.slint", config).expect("the interface compiles");

    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        let version = env!("CARGO_PKG_VERSION");
        let macros = [
            format!("VERSION_TEXT=\"{version}\""),
            format!("VERSION_NUMBERS={},0", version.replace('.', ",")),
            "NAME_TEXT=\"tools-slint\"".into(),
            "FILE_TEXT=\"tools-slint.exe\"".into(),
            "DESCRIPTION_TEXT=\"Tools Slint\"".into(),
        ];
        embed_resource::compile("../packaging/windows.rc", &macros).manifest_required().expect("the icon and version compile");
        println!("cargo:rerun-if-changed=../packaging");
    }
}
