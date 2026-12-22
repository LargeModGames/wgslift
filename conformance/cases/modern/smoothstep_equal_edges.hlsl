//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
//! uniform k: float4 = 1 1 0.75 0
//! tolerance ulp=2
// Two equal edges make a step. WGSL does not define them, and Vulkan gives another value.
cbuffer C {
    float4 k;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float x = floor(p.x);
    float2 constant = smoothstep(float2(1, k.w), 1, x);
    return float4(constant, smoothstep(k.x, k.y, x), smoothstep(1, 1, x));
}
