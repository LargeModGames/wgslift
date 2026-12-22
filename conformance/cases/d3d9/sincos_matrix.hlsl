//! dialect d3d9
//! pixel 4x4
//! input TEXCOORD0: u(0,1) v(0,1)
//! tolerance abs=0.001
float4 main(float2 uv : TEXCOORD0) : COLOR0 {
    float2x2 s, c;
    sincos(float2x2(uv, uv.yx), s, c);
    return float4(s[0], c[1]);
}
