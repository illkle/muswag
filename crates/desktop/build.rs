fn main() {
    println!("cargo:rerun-if-changed=muswag.rc");
    println!("cargo:rerun-if-changed=icons/muswag.ico");
    embed_resource::compile_for("muswag.rc", ["muswag"], embed_resource::NONE)
        .manifest_required()
        .expect("could not embed the Windows app icon");
}
