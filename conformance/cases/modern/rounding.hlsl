//! # round goes to the even number.
//! pixel 64x16
//! input TEXCOORD0: u(-7.875,8.125) v(-1,1)
//! tolerance ulp=0
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    return float4(floor(p.x) + 10 * ceil(p.x), frac(p.x), round(p.x), trunc(p.x) + sign(p.y) * 100);
}
