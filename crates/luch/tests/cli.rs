use std::process::Command;

fn luch() -> Command {
    Command::new(env!("CARGO_BIN_EXE_luch"))
}

#[test]
fn no_args_prints_usage_and_exits_2() {
    let out = luch().output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("usage: luch <check|run> <file>"));
}

#[test]
fn missing_file_errors() {
    let out = luch()
        .args(["check", "/definitely/missing.luch"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("luch: cannot read /definitely/missing.luch:"));
}
