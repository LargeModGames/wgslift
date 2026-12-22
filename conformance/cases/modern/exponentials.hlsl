//! pixel 32x32
//! input TEXCOORD0: u(-4,4) v(0.1,5)
//! tolerance ulp=32 abs=1e-5
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    return float4(pow(p.y, p.x), exp(p.x) + exp2(p.x), log(p.y) + log2(p.y) + log10(p.y), rsqrt(p.y) + sqrt(p.y) + rcp(p.y));
}
