//! # Square matrices in a constant buffer, by column
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-per-component-math
//! compute 1
//! uniform a: float4x4 = 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16
//! uniform d: float3x3 = 2 0 1 0 3 0 1 0 4
//! output result: float4[6] = 0
cbuffer Values : register(b0) {
    float4x4 a;
    float3x3 d;
};
RWStructuredBuffer<float4> result : register(u0);
[numthreads(1, 1, 1)]
void main() {
    float4 v = float4(1, 2, 3, 4);
    result[0] = mul(a, v);
    result[1] = mul(v, a);
    result[2] = a[1];
    result[3] = float4(a._m02, a._m20, d._m02, a._23);
    result[4] = float4(mul(d, v.xyz), determinant(d));
    result[5] = mul(a, transpose(a))[2];
}
