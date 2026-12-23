//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
//! uniform k: uint4 = 300 7000 35 2
// A shift uses the low five bits of each count. naga rejects the constant one here.
cbuffer C {
    uint4 k;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    uint2 a = k.xy >> uint2(35, k.z);
    a <<= uint2(k.w, 33);
    return float4(a, p.xy);
}
