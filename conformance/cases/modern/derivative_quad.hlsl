//! # ddx is ddx_coarse in shader model 5: one value for the four pixels of a quad.
//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! tolerance abs=1e-6
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    return float4(ddx(p.x * p.y), ddy(p.x * p.y), fwidth(p.x * p.y), 1);
}
