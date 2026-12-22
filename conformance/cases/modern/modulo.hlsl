//! # fmod and % keep the sign of the left side.
//! pixel 32x32
//! input TEXCOORD0: u(-16,16) v(1,9)
//! tolerance ulp=2 abs=2e-5
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float whole;
    float part = modf(p.x * 0.3, whole);
    return float4(fmod(p.x, p.y), p.x % 3, part, whole);
}
