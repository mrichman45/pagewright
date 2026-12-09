#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod access;
mod busy;
mod cert;
mod cli;
mod content;
mod engine;
mod errlog;
mod export;
mod extra;
mod ffi;
mod fonts;
mod formjs;
mod forms;
mod geom;
mod history;
mod html;
mod import;
mod linearize;
mod merge;
mod more;
mod print;
mod profiles;
mod script;
mod selftest;
mod shell;
mod sign;
mod structure;
mod speech;
mod spell;
mod tidy;
mod surgery;
#[cfg(test)]
mod tests;
mod tools;
mod update;
mod ui;

fn main() {
    errlog::catch_crashes();
    shell::terminal();
    let a: Vec<String> = std::env::args_os().skip(1).map(|s| s.to_string_lossy().into_owned()).collect();
    let code = match a.first().map(String::as_str) {
        Some("tool") => cli::tool(&a[1..]),
        Some("--job") => cli::job(),
        Some("--script") => formjs::child(),
        Some("--help" | "-h") => {
            cli::help();
            0
        }
        Some("--menu") => std::env::current_exe().map_err(Into::into).and_then(|e| shell::menu(&e, a.get(1).is_none_or(|x| x != "off"))).map(|_| 0).unwrap_or(1),
        Some("--test") => selftest::main(),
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
    if let Some(k) = files.iter().position(|f| f.as_os_str() == "--debug") {
        files.remove(k);
        shell::debug();
    }
    let soft = files.first().is_some_and(|f| f.as_os_str() == "--software");
    if soft {
        files.remove(0);
    }
    update::clean_up();
    let r = if soft { ui::run_software(files) } else { ui::run(files) };
    update::restart();
    let Err(e) = r else { return 0 };
    eprintln!("{e}");
    log::warn!("Trying again without a graphics driver");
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
