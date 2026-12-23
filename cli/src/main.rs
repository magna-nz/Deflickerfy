fn main() -> std::process::ExitCode {
    deflickerfy::command::run(std::env::args_os().skip(1))
}
