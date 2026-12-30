//! 模拟器从隔离临时目录读取样例，避免请求 Mac 文稿目录权限。
pub fn dir() -> std::path::PathBuf {
    std::env::var_os("MOLE_TEST_SCENES")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scene"))
}
