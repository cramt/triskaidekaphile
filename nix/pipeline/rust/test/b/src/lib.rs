pub fn answer() -> u32 {
    a::twice(a::base() / 2) + 1 + m::one!() + a::twice(0u32)
}

pub fn greeting() -> &'static str {
    a::GREETING
}
