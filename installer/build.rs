use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=RENDER_BRIDGE_DOCS_REF");
    let docs_ref = env::var("RENDER_BRIDGE_DOCS_REF").unwrap_or_else(|_| "main".into());
    assert!(
        docs_ref == "main"
            || (docs_ref.len() == 40 && docs_ref.bytes().all(|b| b.is_ascii_hexdigit())),
        "The Render Bridge documentation reference must be main or a full Git commit SHA."
    );
    println!(
        "cargo:rustc-env=RENDER_BRIDGE_DOCS_REF={}",
        docs_ref.to_ascii_lowercase()
    );

    println!("cargo:rerun-if-changed=assets/render-bridge.ico");
    println!("cargo:rerun-if-changed=assets/render-bridge.res");
    println!("cargo:rerun-if-changed=assets/render-bridge-app.res");
    println!("cargo:rerun-if-changed=build.rs");

    // Release builds make two programs from this crate. RENDER_BRIDGE_ROLE=app
    // builds the installed app, which Windows lists as "Render Bridge". The
    // setup build then embeds that app from RENDER_BRIDGE_APP_EXE, so setup
    // never installs a copy of itself.
    println!("cargo::rustc-check-cfg=cfg(render_bridge_app)");
    println!("cargo::rustc-check-cfg=cfg(render_bridge_embedded_app)");
    println!("cargo:rerun-if-env-changed=RENDER_BRIDGE_ROLE");
    println!("cargo:rerun-if-env-changed=RENDER_BRIDGE_APP_EXE");
    let app = match env::var("RENDER_BRIDGE_ROLE").as_deref() {
        Ok("app") => true,
        Ok("setup") | Err(_) => false,
        Ok(_) => panic!("RENDER_BRIDGE_ROLE must be app or setup."),
    };
    if app {
        println!("cargo:rustc-cfg=render_bridge_app");
    } else if let Some(path) = env::var_os("RENDER_BRIDGE_APP_EXE").filter(|path| !path.is_empty())
    {
        let path = PathBuf::from(path);
        assert!(
            path.is_absolute() && path.is_file(),
            "RENDER_BRIDGE_APP_EXE must name the built Render Bridge app."
        );
        println!("cargo:rerun-if-changed={}", path.display());
        println!("cargo:rustc-cfg=render_bridge_embedded_app");
        println!("cargo:rustc-env=RENDER_BRIDGE_APP_EXE={}", path.display());
    }

    // A compiled Windows resource is architecture-independent. Regenerate it
    // in assets with the Windows SDK: rc /nologo /fo render-bridge.res render-bridge.rc
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest path"));
        println!(
            "cargo:rustc-link-arg={}",
            root.join(if app {
                "assets/render-bridge-app.res"
            } else {
                "assets/render-bridge.res"
            })
            .display()
        );
    }
}
