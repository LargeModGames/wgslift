//! # Matrices, arrays and structs in constant buffers.
//! pixel 8x4
//! uniform m: float[12] = random(1,-2,2)
//! uniform r: float[6] = random(2,-2,2)
//! uniform a: float[5] = random(3,-2,2)
//! uniform ms: float[18] = random(4,-2,2)
//! uniform s[0].x: float[3] = random(5,-2,2)
//! uniform s[0].y: float[2] = random(6,-2,2)
//! uniform s[1].x: float[3] = random(7,-2,2)
//! uniform s[1].y: float[2] = random(8,-2,2)
//! uniform on: bool = 1
//! uniform last: float2 = 5 6
//! uniform far_: float = 9
//! uniform near_: float = 0.5
//! input TEXCOORD0: u(-1,1) v(-1,1)
//! tolerance ulp=8 abs=1e-6
struct S { float3 x; float2 y; };
cbuffer First { float3x4 m; row_major float2x3 r; float a[5]; float2x3 ms[3]; bool on; float2 last; S s[2]; };
cbuffer Second : register(b3) { float far_ : packoffset(c7.y); float near_ : packoffset(c1); };
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    int i = int(pos.x), k = int(pos.y);
    float4 v = float4(p, 1, p.x);
    float4 o = mul(float3(p, 1), m) + mul(m, v).xyzz + mul(p, r).xyzz + mul(r, v.xyz).xyxy;
    o += a[i % 5] + mul(p, ms[k % 3]).xyzx + s[i % 2].x.xyzz * s[k % 2].y.xyxy;
    o += m[k % 3][i % 4] + r._m12_m01.xyxy + ms[i % 3]._21;
    return on ? o + last.xyxy + far_ * near_ : 0;
}
