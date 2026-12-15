fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=windows/headroom.rc");
        println!("cargo:rerun-if-changed=windows/Headroom.ico");
        embed_resource::compile("windows/headroom.rc", embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed the Headroom icon");
    }
}
