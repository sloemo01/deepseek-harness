use std::env;
use std::process::ExitCode;

use dsh_platform_packaging_harness::{discover_repo_root, run_validation};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    let strict = args.iter().any(|a| a == "--strict");

    let root = discover_repo_root();
    let report = run_validation(&root);

    if json {
        print!("{}", report.to_json());
    } else {
        print!("{}", report.to_text());
    }

    if report.failed_count() > 0 || (strict && report.gap_count() > 0) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
