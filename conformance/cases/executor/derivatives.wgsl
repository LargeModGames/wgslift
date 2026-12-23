@fragment
fn main(@location(0) p: vec2<f32>) -> @location(0) vec4<f32> {
    let f = p.x * p.y;
    return vec4<f32>(dpdxCoarse(f), dpdyCoarse(f), dpdxFine(f), dpdyFine(f));
}
