use std::path::PathBuf;

mod windows_resources {
    include!("../../assets/build/windows_resources.rs");
}

use windows_resources::{embed_windows_identity, WinIdentity};

fn main() {
    let pkg = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    println!("cargo:rerun-if-changed={}", pkg.join("build.rs").display());
    embed_windows_identity(WinIdentity {
        manifest: "..\\..\\assets\\windows\\setup.manifest",
        description: "OpenCode SparkProxy Setup",
        internal_name: "opencode-sparkproxy-setup",
        original_filename: "opencode-sparkproxy-setup.exe",
        product: "OpenCode-SparkProxy",
        company: "Amin İsmayılov",
        icons: &[
            ("1", "..\\..\\assets\\app.ico"),
            ("2", "..\\..\\assets\\app_idle.ico"),
            ("3", "..\\..\\assets\\app_err.ico"),
        ],
        bin: Some("opencode-sparkproxy-setup"),
    });
}
