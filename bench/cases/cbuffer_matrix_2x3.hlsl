//! # A matrix with 2 rows and 3 columns in a constant buffer
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-per-component-math
//! compute 1
//! uniform b: float2x3 = 1 2 3 4 5 6
//! output result: float4[2] = 0
cbuffer Values : register(b0) {
    float2x3 b;
};
RWStructuredBuffer<float4> result : register(u0);
[numthreads(1, 1, 1)]
void main() {
    float3 v = float3(1, 2, 3);
    result[0] = float4(mul(b, v), b[1].z, b._m01);
    result[1] = float4(mul(v.xy, b), b._23);
}
