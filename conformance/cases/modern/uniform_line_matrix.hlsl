//! pixel 4x4
//! reference d3d11
//! uniform a: float3x1 = 1 2 3
//! uniform b: float1x3 = 4 5 6
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// A matrix with one register for each number.
cbuffer C {
    row_major float3x1 a;
    float1x3 b;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return float4(a._11, a._31, b._11, b._13);
}
