//! # Conversions that FXC makes without a cast.
//! compute 1
//! hlsl 2018
//! reference d3d11
//! buffer source: float4[4] = 1.75 -2.75 0 1e3 0.5 7 -0.5 2 3 4 5 6 -1 0 1 2
//! output result: float4[12] = 0
StructuredBuffer<float4> source : register(t0);
RWStructuredBuffer<float4> result : register(u0);

struct Pair { float2 a; int2 b; };
min16float lower(min16float v) { return v * 2; }

[numthreads(1, 1, 1)]
void main()
{
    float4 v = source[0];
    float3 shorter = v;
    int4 whole = v;
    bool4 truth = v;
    float2x2 square = source[1];
    float4 back = square;
    Pair pair = (Pair)source[2];
    float3x3 wide = (float3x3)float4x4(source[0], source[1], source[2], source[3]);
    float row[4] = (float[4])source[3];
    result[0] = float4(shorter, 1);
    result[1] = whole;
    result[2] = truth;
    result[3] = back;
    result[4] = float4(square[1], square._m00_m11);
    result[5] = float4(pair.a, pair.b);
    result[6] = float4(wide[2], wide._m12);
    result[7] = float4(row[3], row[2], row[1], row[0]);
    result[8] = lower(v.x);
    result[9] = v.x > 0 ? source[1] : source[2];
    result[10] = (v > 0) * source[3] + truth;
    result[11] = float4(mul(source[1], source[3]), dot(v.xy, 2), all(truth), any(truth));
}
