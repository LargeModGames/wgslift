//! dialect d3d9
//! pixel 4x4
//! input TEXCOORD0: u(0,1) v(0,1)
//! tolerance abs=0.001
// FXC writes the cosine last. DXC writes the sine last, so only d3d9 has one answer.
float4 main(float2 uv : TEXCOORD0) : COLOR0 {
    float4 v = 0.0;
    sincos(uv.x, v.w, v[3]);
    return v;
}
