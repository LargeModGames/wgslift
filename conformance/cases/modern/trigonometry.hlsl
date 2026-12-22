//! pixel 32x32
//! input TEXCOORD0: u(-1,1) v(-3,3)
//! tolerance ulp=16 abs=1e-3
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float s, c;
    sincos(p.y, s, c);
    return float4(s * c + tan(p.x), asin(p.x) + acos(p.x * 0.5), atan2(p.y, p.x), sinh(p.x) + cosh(p.y) + tanh(p.y));
}
