//! pixel 4x4
//! uniform a: int2x2 = 1 2 3 4
//! uniform b: uint3x2 = 5 6 7 8 9 10
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// WGSL has no integer matrix, and a uniform array needs a stride of 16.
cbuffer C {
    int2x2 a;
    uint3x2 b;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return float4(a._12, a._21, b._12, b._31);
}
