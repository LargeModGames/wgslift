//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! tolerance abs=1e-6
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float f = p.x * p.y;
    return float4(ddx_coarse(f), ddy_coarse(f), ddx_fine(f), ddy_fine(f));
}
