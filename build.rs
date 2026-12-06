fn main() {
    println!("cargo:rustc-check-cfg=cfg(embedded_cloudflared)");
    println!("cargo:rerun-if-env-changed=TRANFERIT_CLOUDFLARED_GZIP");
    if let Some(helper) = std::env::var_os("TRANFERIT_CLOUDFLARED_GZIP") {
        let helper = std::fs::canonicalize(helper).expect("locate compressed cloudflared");
        println!("cargo:rerun-if-changed={}", helper.display());
        println!(
            "cargo:rustc-env=TRANFERIT_EMBEDDED_CLOUDFLARED={}",
            helper.display()
        );
        println!("cargo:rustc-cfg=embedded_cloudflared");
    }

    println!("cargo:rerun-if-changed=assets/tranferit.ico");
    println!("cargo:rerun-if-changed=tranferit.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("tranferit.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Windows application icon");
    }
}
