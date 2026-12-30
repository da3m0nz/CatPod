//! CatPod for Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use catpod::win;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a.eq_ignore_ascii_case(flag));
    let after = |flag: &str| args.iter().position(|a| a.eq_ignore_ascii_case(flag)).map(|i| args[i + 1..].to_vec());
    if let Some(rest) = after("--admin") {
        win::admin::main(rest.first().map_or("", String::as_str));
    } else if let Some(paths) = after("--locks") {
        // From Explorer's "What's Using This": hand the paths to the running CatPod, or start one.
        if !win::app::send_locks(&paths) {
            win::app::main(false, paths);
        }
    } else if has("--service") {
        win::service::run();
    } else if has("--install-service") {
        std::process::exit(if win::service::install(true).is_ok() { 0 } else { 1 });
    } else if has("--uninstall-service") {
        std::process::exit(if win::service::install(false).is_ok() { 0 } else { 1 });
    } else {
        win::app::main(has("--login"), Vec::new());
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("CatPod runs on Windows. The search core builds and tests on any platform.");
}
