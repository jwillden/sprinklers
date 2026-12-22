fn main() {
    // The software renderer draws text from glyphs embedded at build time,
    // so fonts and images are compiled into the binary.
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer);
    slint_build::compile_with_config("slint/main.slint", config).expect("compile main.slint");
}
