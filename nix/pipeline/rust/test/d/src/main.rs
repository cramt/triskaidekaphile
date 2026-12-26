#[cfg(d_cfg)]
fn cfg() -> &'static str {
    "cfg"
}

fn main() {
    println!(
        "{} {} {} {}",
        d::lib_says(),
        env!("D_ENV"),
        cfg(),
        include_str!(concat!(env!("OUT_DIR"), "/bin.txt"))
    );
}
