use std::process::ExitCode;

fn main() -> ExitCode {
    match microvidaris::cli::parse(std::env::args_os().skip(1)).and_then(microvidaris::cli::execute)
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            if error.exit_code() == 2 {
                eprintln!("Use --help for usage.");
            }
            ExitCode::from(error.exit_code())
        }
    }
}
