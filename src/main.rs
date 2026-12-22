use microvidaris::{cli, keys, locale::Locale};
use std::process::ExitCode;

fn main() -> ExitCode {
    let locale = Locale::from_env();
    match cli::parse(std::env::args_os().skip(1))
        .and_then(|action| cli::execute_localized(action, locale))
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", cli::error_message(&error, locale));
            let code = error.exit_code();
            if code == 2 {
                eprintln!("{}", locale.translate(keys::CLI_USAGE_HINT, &[]));
            }
            ExitCode::from(code)
        }
    }
}
