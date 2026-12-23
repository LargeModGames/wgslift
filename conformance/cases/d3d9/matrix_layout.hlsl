//! dialect d3d9
//! # The packing keywords change where the host writes a matrix, not its value.
//! pixel 16x16
//! uniform r: float3x2 = 1 2 3 4 5 6
//! uniform c: float3x2 = 1 2 3 4 5 6
//! uniform d: float3x2 = 1 2 3 4 5 6
//! uniform a: float[18] = 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18
//! uniform n: int[1] = 3
//! uniform b: float[16] = 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16
row_major float3x2 r;
column_major float3x2 c;
float3x2 d;
float3x2 a[3];
int n;
float4x2 b[2];
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float3 x = mul(r, p);
    float3 y = mul(c, p);
    float3 z = mul(d, p);
    // Two rows of `a` fit in one register.
    int i = p.x * 3;
    int j = p.y * 3;
    x.x += a[1][i].x * 100 + a[i][j].y;
    y.y += a[i][1].x * 100 + a[2][clamp(j, 0, 1)][1];
    // `b` needs an alignment of its own after `n`.
    z.z += b[1][i].x * 100 + b[i / 2][n].y * n;
    return float4(x.x, y.y, z.z, r[2][0] * 100 + c[2][0] * 10 + d._31);
}
