//! `quiet` on its own (development, Linux packages). The macOS and Windows apps
//! run the same code from their own binary (src/main.rs `cli_args`).

fn main() { quiet_cli::main(std::env::args().skip(1).collect()) }
