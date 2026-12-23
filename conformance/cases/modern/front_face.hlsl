//! pixel 8x8
float4 main(float4 pos : SV_Position, bool front : SV_IsFrontFace) : SV_Target {
    return float4(pos.xy, front, pos.w);
}
