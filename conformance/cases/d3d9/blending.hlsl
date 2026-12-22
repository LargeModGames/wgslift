//! dialect d3d9
//! pixel 32x32
//! input TEXCOORD0: u(-0.5,1.5) v(-0.5,1.5)
//! tolerance ulp=4 abs=1e-6
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return float4(saturate(p.x), smoothstep(0.2, 0.7, p.x), lerp(3, -5, p.y),
                  clamp(p.x, 0.25, 0.5) + step(0.5, p.y) * 2 + max(p.x, p.y) - min(p.x, 0.1));
}
