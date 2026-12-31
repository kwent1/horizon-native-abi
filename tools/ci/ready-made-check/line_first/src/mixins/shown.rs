fn shown(value: std::io::Result<std::path::PathBuf>) -> std::io::Result<std::path::PathBuf> {
    value.map(|path| path.join("inside"))
}
