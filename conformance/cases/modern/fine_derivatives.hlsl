//! # `ddx` is the coarse derivative: one for each 2x2 pixels.
//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! # The values reach 16, and one step there is 1e-6.
//! tolerance abs=4e-6
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float f = p.x * p.x * p.y + p.y * p.y * 3;
    return float4(ddx_fine(f), ddy_fine(f), ddx_coarse(f) - ddx(f), ddy_coarse(f) + ddy(f));
}
