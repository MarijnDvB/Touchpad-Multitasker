fn main() {
    println!("cargo:rerun-if-changed=res/sweep.rc");
    println!("cargo:rerun-if-changed=res/sweep.manifest");
    println!("cargo:rerun-if-changed=res/sweep.ico");
    embed_resource::compile("res/sweep.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
