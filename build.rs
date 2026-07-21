fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("material".into());
    slint_build::compile_with_config("src/ui.slint", config).unwrap();
}
