fn main() {
    println!("cargo:rerun-if-changed=assets/tranferit.ico");
    println!("cargo:rerun-if-changed=tranferit.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("tranferit.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Windows application icon");
    }
}
