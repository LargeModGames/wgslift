//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
//! uniform k: uint4 = 3 2000000000 7 1
// The NVIDIA compiler fails for this test when naga guards the division against 0.
cbuffer C {
    uint4 k;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return k.x > 4294967295u / k.y;
}
