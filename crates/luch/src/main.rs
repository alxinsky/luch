use std::io::Write;
use std::process::exit;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 || (args[0] != "check" && args[0] != "run") {
        eprintln!("usage: luch <check|run> <file>");
        exit(2);
    }

    let cmd = &args[0];
    let path = &args[1];
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("luch: cannot read {}: {}", path, err);
            exit(1);
        }
    };

    match cmd.as_str() {
        "check" => match luch::check_source(&source) {
            Ok(_) => {}
            Err(diags) => {
                for diag in &diags {
                    eprintln!("{}", diag.render(path, &source));
                }
                exit(1);
            }
        },
        "run" => match luch::run_source(&source) {
            Ok(result) => {
                print!("{}", result.output);
                let _ = std::io::stdout().flush();
                exit(result.exit_code);
            }
            Err(diags) => {
                for diag in &diags {
                    eprintln!("{}", diag.render(path, &source));
                }
                exit(1);
            }
        },
        _ => {
            eprintln!("usage: luch <check|run> <file>");
            exit(2);
        }
    }
}
