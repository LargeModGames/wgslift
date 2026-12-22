//! dialect d3d9
//! pixel 16x16
//! uniform lights[0].color: float3 = 1 0.5 0.25
//! uniform lights[0].power: float = 2
//! uniform lights[1].color: float3 = 0.1 0.2 0.3
//! uniform lights[1].power: float = 3
//! uniform weights: float[3] = 0.5 0.25 0.125
struct Light { float3 color; float power; };
Light lights[2];
float weights[3];
float3 shade(Light l, float w) { l.color *= l.power * w; return l.color; }
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float3 c = shade(lights[0], p.x) + shade(lights[1], p.y);
    return float4(c, weights[0] + weights[1] * 10 + weights[2] * 100 + lights[1].power);
}
