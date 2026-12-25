//! CatPod for Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use catpod::win;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a.eq_ignore_ascii_case(flag));
    if has("--service") {
        win::service::run();
    } else if has("--install-service") {
        std::process::exit(if win::service::install(true).is_ok() { 0 } else { 1 });
    } else if has("--uninstall-service") {
        std::process::exit(if win::service::install(false).is_ok() { 0 } else { 1 });
    } else {
        win::app::main(has("--login"));
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("CatPod runs on Windows. The search core builds and tests on any platform.");
}
