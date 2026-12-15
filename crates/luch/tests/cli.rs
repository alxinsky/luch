use std::path::Path;
use std::process::{Command, Output};

fn luch() -> Command {
    Command::new(env!("CARGO_BIN_EXE_luch"))
}

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn output_of(args: &[&str]) -> Output {
    luch().args(args).output().unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn no_args_prints_usage_and_exits_2() {
    let out = luch().output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let stderr = stderr(&out);
    assert!(stderr.contains("usage: luch <check|run> <file>"));
}

#[test]
fn missing_file_errors() {
    let out = luch()
        .args(["check", "/definitely/missing.luch"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = stderr(&out);
    assert!(stderr.starts_with("luch: cannot read /definitely/missing.luch:"));
}

#[test]
fn runs_hello_world() {
    let path = fixture("hello.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "hello, luch\n");
    assert_eq!(stderr(&out), "");
}

#[test]
fn runs_fibonacci() {
    let path = fixture("fib.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "55");
}

#[test]
fn propagates_main_exit_code() {
    let path = fixture("exit7.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(stdout(&out), "");
}

#[test]
fn check_succeeds_silently_on_valid_file() {
    let path = fixture("hello.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "");
    assert_eq!(stderr(&out), "");
}

#[test]
fn check_reports_syntax_error() {
    let path = fixture("syntax_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let expected_prefix = format!("{}:1:", path.display());
    assert!(err.starts_with(&expected_prefix), "stderr was {err:?}");
    assert!(err.contains("error: expected ';'"), "stderr was {err:?}");
}

#[test]
fn check_and_run_report_type_error() {
    let path = fixture("type_error.luch");
    for cmd in ["check", "run"] {
        let out = output_of(&[cmd, path.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(stdout(&out), "");
        assert!(stderr(&out).contains("error: if condition must be bool, found int"));
    }
}

#[test]
fn run_reports_runtime_error() {
    let path = fixture("div_zero.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("error: runtime error: division by zero"));
}

#[test]
fn run_missing_file_errors() {
    let out = output_of(&["run", "/definitely/missing.luch"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).starts_with("luch: cannot read"));
}

#[test]
fn runs_struct_fixture() {
    let path = fixture("structs.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "347570\n");
    assert_eq!(stderr(&out), "");
}

#[test]
fn runs_enum_fixture() {
    let path = fixture("enums.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "92003-1\n");
    assert_eq!(stderr(&out), "");
}

#[test]
fn check_reports_missing_field() {
    let path = fixture("missing_field.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let prefix = format!("{}:7:15:", path.display());
    assert!(err.starts_with(&prefix), "stderr was {err:?}");
    assert!(
        err.contains("error: missing field 'y' in struct 'Point'"),
        "stderr was {err:?}"
    );
}

#[test]
fn check_reports_non_exhaustive_switch() {
    let path = fixture("nonexhaustive.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let green = format!(
        "{}:8:5: error: non-exhaustive switch: missing variant 'Green'",
        path.display()
    );
    let blue = "error: non-exhaustive switch: missing variant 'Blue'";
    assert!(err.contains(&green), "stderr was {err:?}");
    assert!(err.contains(blue), "stderr was {err:?}");
}

#[test]
fn check_reports_utf8_fixture_diagnostic() {
    let path = fixture("utf8_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!(
        "{}:8:24: error: struct 'Point' has no field 'z'",
        path.display()
    );
    assert!(err.contains(&expected), "stderr was {err:?}");
}

#[test]
fn runs_ownership_fixture() {
    let path = fixture("ownership.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        stdout(&out),
        "2\nconsume1\ndrop1\n94\ndrop4\ndrop3\ndrop2\n"
    );
    assert_eq!(stderr(&out), "");
}

#[test]
fn check_reports_moved_error() {
    let path = fixture("moved_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!("{}:16:12: error: use of moved value 'f'", path.display());
    assert!(err.contains(&expected), "stderr was {err:?}");
}

#[test]
fn check_reports_alias_error() {
    let path = fixture("alias_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!(
        "{}:11:12: error: conflicting arguments for place 'x' in call to 'add'",
        path.display()
    );
    assert!(err.contains(&expected), "stderr was {err:?}");
}

#[test]
fn check_reports_bad_drop() {
    let path = fixture("bad_drop.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!(
        "{}:5:11: error: drop parameter must be inout",
        path.display()
    );
    assert!(err.contains(&expected), "stderr was {err:?}");
}

#[test]
fn check_reports_m2_utf8_crlf_error() {
    let path = fixture("m2_utf8_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!("{}:17:12: error: use of moved value 'f'", path.display());
    assert!(err.contains(&expected), "stderr was {err:?}");
}

#[test]
fn runs_m3_generics_fixture() {
    let path = fixture("generics.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "7\n21\n33\ntruetrue\ndrop5\n4\ndrop4\n");
    assert_eq!(stderr(&out), "");
}

#[test]
fn runs_m3_prelude_fixture() {
    let path = fixture("prelude.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "3\nnone\n5\nbad\n3\n7\n");
    assert_eq!(stderr(&out), "");
}

#[test]
fn check_reports_m3_generic_error() {
    let path = fixture("generic_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!(
        "{}:5:5: error: cannot infer type parameter 'T' in call to 'f'",
        path.display()
    );
    assert!(err.contains(&expected), "stderr was {err:?}");
}

#[test]
fn check_reports_m3_constraint_error() {
    let path = fixture("constraint_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!(
        "{}:15:15: error: type 'Point' does not satisfy interface 'Ordered': no matching function 'less'",
        path.display()
    );
    assert!(err.contains(&expected), "stderr was {err:?}");
}

#[test]
fn check_reports_m3_utf8_crlf_error() {
    let path = fixture("m3_utf8_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!(
        "{}:8:14: error: cannot apply '<' to Point and Point",
        path.display()
    );
    assert!(err.contains(&expected), "stderr was {err:?}");
}

#[test]
fn runs_m4_errors_fixture() {
    let path = fixture("errors.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        stdout(&out),
        "err:zero\nerr:negative\nerr:generic\n7\n9\n12\n"
    );
    assert_eq!(stderr(&out), "");
}

#[test]
fn runs_m4_try_catch_fixture() {
    let path = fixture("try_catch.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "caughtdone0ret425innerouter5");
    assert_eq!(stderr(&out), "");
}

#[test]
fn runs_m4_error_drop_order_fixture() {
    let path = fixture("error_drop_order.luch");
    let out = output_of(&["run", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "d2\nd1\nh\nd4\nd3\nbad\nd5\n");
    assert_eq!(stderr(&out), "");
}

#[test]
fn check_reports_m4_try_type_error() {
    let path = fixture("try_type_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!(
        "{}:6:13: error: try error type int does not match function 'load' error type string",
        path.display()
    );
    assert!(err.contains(&expected), "stderr was {err:?}");
}

#[test]
fn check_reports_m4_utf8_crlf_error() {
    let path = fixture("m4_utf8_error.luch");
    let out = output_of(&["check", path.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    let expected = format!(
        "{}:3:5: error: return expression must have success type 'int' or error type 'string', found 'bool'",
        path.display()
    );
    assert!(err.contains(&expected), "stderr was {err:?}");
}
