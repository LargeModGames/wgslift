//! # Conversions truncate toward zero and bool is 0 or 1. FXC keeps the sign of zero.
//! pixel 64x16
//! input TEXCOORD0: u(-4.1,4.3) v(-1,1)
//! tolerance ulp=0
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    int i = p.x;
    uint u = abs(p.x) * 1000;
    bool b = p.y > 0;
    bool c = (int)p.x;
    return float4(i, u, b + c * 2, (float)(uint)i / 65536);
}
