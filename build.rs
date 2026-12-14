fn main() {
    println!("cargo:rerun-if-changed=res/catpod.rc");
    println!("cargo:rerun-if-changed=res/catpod.ico");
    println!("cargo:rerun-if-changed=res/catpod.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("res/catpod.rc", embed_resource::NONE);
    }
}
