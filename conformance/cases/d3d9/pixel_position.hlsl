//! dialect d3d9
//! pixel 16x8
float4 main(float2 pos : VPOS, float face : VFACE) : COLOR0 {
    return float4(pos, face, 1);
}
