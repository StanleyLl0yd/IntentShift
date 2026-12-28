fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("intentshift-bench {}", env!("CARGO_PKG_VERSION"))
        }
        _ => print_help(),
    }
}

fn print_help() {
    println!(
        "intentshift-bench {}\nOffline synthetic layout-conversion benchmark and CLI harness.\n\nUsage: intentshift-bench [OPTIONS]\n\nOptions:\n  --version   Print version\n  --help      Print this help\n",
        env!("CARGO_PKG_VERSION")
    );
}
