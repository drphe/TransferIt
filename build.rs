fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-changed=miniwebdav.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("miniwebdav.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Windows application icon");
    }
}
