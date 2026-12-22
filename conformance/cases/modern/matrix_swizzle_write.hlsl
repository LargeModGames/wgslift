//! pixel 16x16
//! uniform m: float3x3 = 1 2 3 4 5 6 7 8 9
cbuffer Transforms { float3x3 m; };
float4 main(float4 pos : SV_Position) : SV_Target {
    float3x3 n = m;
    n._m02_m20 = n._m20_m02 * pos.xy;
    return float4(n._m02, n._m20, n._m11, 1);
}
