//! # A row_major matrix in a constant buffer
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-per-component-math
//! compute 1
//! uniform c: float4x4 = 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16
//! output result: float4[3] = 0
cbuffer Values : register(b0) {
    row_major float4x4 c;
};
RWStructuredBuffer<float4> result : register(u0);
[numthreads(1, 1, 1)]
void main() {
    float4 v = float4(1, 2, 3, 4);
    result[0] = mul(c, v);
    result[1] = mul(v, c);
    result[2] = float4(c[1].xy, c._m02, c._m20);
}
