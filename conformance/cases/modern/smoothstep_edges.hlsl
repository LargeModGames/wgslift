//! # Between equal edges `smoothstep` is a step. Vulkan drivers give any number when
//! # they can prove that the edges are equal.
//! pixel 32x32
//! input TEXCOORD0: u(-4,4) v(-4,4)
//! uniform zero: float = 0
//! tolerance ulp=8 abs=1e-6
float zero;
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float soft = 0;
    float edge = p.x * 0.5;
    float2 steps = smoothstep(edge - soft, edge + soft, p.yx);
    float2 whole = round(p);
    return float4(steps.x + 2 * steps.y, smoothstep(0.5, 0.5 + zero, p.x),
                  smoothstep(whole.x, whole.y, 0.5), smoothstep(edge, edge, p.y) + smoothstep(1, 0, p.x));
}
