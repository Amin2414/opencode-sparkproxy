use std::path::PathBuf;

mod windows_resources {
    include!("../../assets/build/windows_resources.rs");
}

use windows_resources::{embed_windows_identity, WinIdentity};

fn main() {
    let pkg = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    println!("cargo:rerun-if-changed={}", pkg.join("build.rs").display());
    embed_windows_identity(WinIdentity {
        manifest: "..\\..\\assets\\windows\\app.manifest",
        description: "OpenCode SparkProxy Tray",
        internal_name: "opencode-sparkproxy",
        original_filename: "opencode-sparkproxy.exe",
        product: "OpenCode-SparkProxy",
        company: "Amin İsmayılov",
        icons: &[
            ("1", "..\\..\\assets\\app.ico"),
            ("2", "..\\..\\assets\\app_idle.ico"),
            ("3", "..\\..\\assets\\app_err.ico"),
        ],
        bin: Some("opencode-sparkproxy"),
    });
}
