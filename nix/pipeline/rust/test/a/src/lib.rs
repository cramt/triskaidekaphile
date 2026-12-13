include!(concat!(env!("OUT_DIR"), "/gen.rs"));

pub const GREETING: &str = env!("A_GREETING");

// generic and inline: a dependent instantiates it from a's metadata, so the
// .rmeta must carry MIR (an --emit=metadata-only run's doesn't)
#[inline]
pub fn twice<T: Copy + std::ops::Add<Output = T>>(x: T) -> T {
    x + x
}

#[cfg(from_build_rs)]
pub fn base() -> u32 {
    GENERATED
}
