//! pixel 4x4
//! reference d3d12
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// HLSL 2021 has functions for the operators that lost their vector form.
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    bool2 a = and(p.xy > 1, p.zw > 0);
    bool2 b = or(p.xy > 3, p.zw < 0);
    return float4(select(a, p.xy, p.zw), select(b, 1.0, 2.0));
}
