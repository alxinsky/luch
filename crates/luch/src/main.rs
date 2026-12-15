fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 || (args[0] != "check" && args[0] != "run") {
        eprintln!("usage: luch <check|run> <file>");
        std::process::exit(2);
    }

    let cmd = &args[0];
    let path = &args[1];
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("luch: cannot read {}: {}", path, err);
            std::process::exit(1);
        }
    };

    let _ = source;
    eprintln!("luch: {} is not implemented yet", cmd);
    std::process::exit(1);
}
