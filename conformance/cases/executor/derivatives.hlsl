//! # ddx is dpdxCoarse in WGSL: every value has the same bits.
//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! wgsl derivatives.wgsl
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float f = p.x * p.y;
    return float4(ddx(f), ddy(f), ddx_fine(f), ddy_fine(f));
}
