//! dialect d3d9
//! # Direct3D uses one derivative for the four pixels of a quad. The derivative of
//! # x * y shows an implementation that uses one for each row and column.
//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! tolerance abs=1e-6
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return float4(ddx(p.x * p.y), ddy(p.x * p.y), fwidth(p.x * p.y), 1);
}
