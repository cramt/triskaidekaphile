use std::{env, fs, path::Path};

fn main() {
    // the bins unit of a split crate takes this script's results from the
    // library unit and must not run it again
    if env::var_os("D_BUILD_SCRIPT_MUST_NOT_RUN").is_some() {
        panic!("d's build script ran in the bins unit");
    }
    let out = env::var("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("bin.txt"), "from OUT_DIR").unwrap();
    println!("cargo:rustc-cfg=d_cfg");
    println!("cargo:rustc-env=D_ENV=from rustc-env");
    // an absolute path under the build directory, as a native library's
    // search path would be
    println!("cargo:rustc-link-search=native={out}");
}
