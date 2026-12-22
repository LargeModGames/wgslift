//! dialect d3d9
//! # The packing keywords change where the host writes a matrix, not its value.
//! pixel 16x16
//! uniform r: float3x2 = 1 2 3 4 5 6
//! uniform c: float3x2 = 1 2 3 4 5 6
//! uniform d: float3x2 = 1 2 3 4 5 6
row_major float3x2 r;
column_major float3x2 c;
float3x2 d;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float3 x = mul(r, p);
    float3 y = mul(c, p);
    float3 z = mul(d, p);
    return float4(x.x, y.y, z.z, r[2][0] * 100 + c[2][0] * 10 + d._31);
}
