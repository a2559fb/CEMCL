fn main() {
    let config = slint_build::CompilerConfiguration::new()
        // The UI integration tests locate controls through Slint element metadata.
        .with_debug_info(cfg!(debug_assertions))
        .with_bundled_translations("res/translation")
        .with_style(String::from("fluent"));
    slint_build::compile_with_config("res/ui/app-window.slint", config).unwrap();
}
