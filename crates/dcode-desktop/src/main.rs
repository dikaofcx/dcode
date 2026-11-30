#[cfg(all(target_os = "linux", feature = "native-gui"))]
mod app;
#[cfg(all(target_os = "linux", feature = "native-gui"))]
mod config;
#[cfg(all(target_os = "linux", feature = "native-gui"))]
mod session;

#[cfg(all(target_os = "linux", feature = "native-gui"))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("dcode-desktop {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "Dcode native Linux desktop client\n\nUsage: dcode-desktop [--version] [--help] [--smoke-test]\n\nSelect a project from the app window. Provider/model settings are read from the usual Dcode configuration."
        );
        return;
    }
    let smoke_test = args.iter().any(|arg| arg == "--smoke-test");
    app::run(smoke_test);
}

#[cfg(not(all(target_os = "linux", feature = "native-gui")))]
fn main() {
    eprintln!(
        "dcode-desktop requires a Linux target and the `native-gui` feature; build with `cargo build -p dcode-desktop --features native-gui`."
    );
    std::process::exit(2);
}
