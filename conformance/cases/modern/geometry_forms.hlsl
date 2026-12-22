//! # Scalars splat, long vectors are cut, and ints and bools are floats.
//! pixel 32x32
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! tolerance ulp=32 abs=1e-5
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float4 v = float4(p, p.x * p.y, 1.5);
    int2 i = int2(p * 3);
    float a = refract(p.x, p.y, 0.7) + dot(v, p) + dot(i, 0.5) + length(i);
    float3 b = cross(v, p.y) + refract(normalize(v.xyz), normalize(v.zyx), 0.8);
    float2 c = reflect(v.xyz, p) + faceforward(p, i, v);
    float d = max(p.x > 0, p.y > 0) + abs(p.x > 1) / 2 + mad(i.x, i.y, 3) / 2;
    return float4(a + d, b.x + c.x, b.y + c.y, b.z);
}
