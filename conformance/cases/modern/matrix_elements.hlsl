//! pixel 16x16
//! input TEXCOORD0: u(0,3) v(-2,2)
//! tolerance abs=2e-6
//! uniform m: float3x3 = 1 2 3 4 5 6 7 8 9
cbuffer Transforms { float3x3 m; };
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float3x3 n = m;
    n[1] = p.xyx;
    n[2][1] += 10;
    n._13 = n._m20 * 2;
    float2x2 s = (float2x2)n;
    float2x2 t = float2x2(p.x, p.y, s._12, s._21);
    t *= s;
    return float4(n[int(p.x)], t._11 + t._22) + float4(n._33, t[1], n[0].z);
}
