// Run the standard-library requester tests with the normal core CI tests.
#[test]
fn python_requester_protocol() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let python = if cfg!(windows) { "python" } else { "python3" };
    let output = std::process::Command::new(python)
        .arg(root.join("crates/lifeboat-core/tests/requester_protocol.py"))
        .output()
        .expect("Python 3.9+ is required for the requester example tests");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
