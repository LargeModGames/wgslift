//! Uses the shaders that `build.rs` translated.

mod grain {
    pub const WGSL: &str = include_str!(concat!(env!("OUT_DIR"), "/grain.wgsl"));
    include!(concat!(env!("OUT_DIR"), "/grain.rs"));
}

fn main() {
    println!("settings: {}, image: {}", grain::SETTINGS, grain::IMAGE);
    println!("{}", grain::WGSL);
}

#[test]
fn the_shader_is_in_the_program() {
    assert_eq!((grain::SETTINGS, grain::IMAGE), (0, 1));
    assert!(grain::WGSL.contains("@fragment"));
}
