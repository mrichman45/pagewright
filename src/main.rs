#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod cli;
mod content;
mod engine;
mod export;
mod ffi;
mod geom;
mod print;
mod sign;
mod surgery;
#[cfg(test)]
mod tests;
mod tools;
mod ui;

fn main() {
    let a: Vec<String> = std::env::args_os().skip(1).map(|s| s.to_string_lossy().into_owned()).collect();
    let code = match a.first().map(String::as_str) {
        Some("tool") => cli::tool(&a[1..]),
        Some("--job") => cli::job(),
        Some("--help" | "-h") => {
            cli::help();
            0
        }
        Some("--version") => {
            println!("pagewright {}", env!("CARGO_PKG_VERSION"));
            0
        }
        _ => match ui::run(std::env::args_os().skip(1).map(Into::into).collect()) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                rfd::MessageDialog::new().set_title("Pagewright").set_description(&e).set_level(rfd::MessageLevel::Error).show();
                1
            }
        },
    };
    std::process::exit(code);
}
