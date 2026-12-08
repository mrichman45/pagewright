#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod access;
mod cert;
mod cli;
mod content;
mod engine;
mod export;
mod extra;
mod ffi;
mod fonts;
mod formjs;
mod forms;
mod geom;
mod merge;
mod print;
mod profiles;
mod script;
mod sign;
mod structure;
mod speech;
mod spell;
mod tidy;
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
        Some("--script") => formjs::child(),
        Some("--help" | "-h") => {
            cli::help();
            0
        }
        Some("--version") => {
            println!("pagewright {}", env!("CARGO_PKG_VERSION"));
            0
        }
        _ => window(),
    };
    std::process::exit(code);
}

fn window() -> i32 {
    let mut files: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let soft = files.first().is_some_and(|f| f.as_os_str() == "--software");
    if soft {
        files.remove(0);
    }
    let r = if soft { ui::run_software(files) } else { ui::run(files) };
    let Err(e) = r else { return 0 };
    eprintln!("{e}");
    if !soft {
        // No usable graphics driver, as in many virtual machines: start again, drawing on the CPU.
        // It has to be a new process because a window system connection can only be made once.
        if let Ok(exe) = std::env::current_exe() {
            if std::process::Command::new(exe).arg("--software").args(std::env::args_os().skip(1)).spawn().is_ok() {
                return 0;
            }
        }
    }
    rfd::MessageDialog::new().set_title("Pagewright").set_description(&e).set_level(rfd::MessageLevel::Error).show();
    1
}
