//! Serves the application, or runs a console command: `cargo run -- cerebra:show`.

use std::process::ExitCode;

fn main() -> ExitCode {
    app::configure().run()
}
