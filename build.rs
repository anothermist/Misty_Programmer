fn main() {
    let path = std::env::var_os("DEP_SLINT_TERM_UI_UI").unwrap();

    let config = slint_build::CompilerConfiguration::new()
        .with_library_paths([("slint-term".into(), std::path::PathBuf::from(path))].into());

    slint_build::compile_with_config("ui/main.slint", config).unwrap();
}
