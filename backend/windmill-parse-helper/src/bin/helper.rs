//! The parse helper alone, for this crate's tests.

fn main() {
    windmill_parse_helper::run_as_helper_if_requested();
    eprintln!("usage: windmill-parse-helper {}", windmill_parse_helper::HELPER_ARG);
    std::process::exit(2);
}
