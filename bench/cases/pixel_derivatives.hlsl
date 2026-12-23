//! # Derivatives of an input in a pixel shader
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-ddx
//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! input TEXCOORD1: v(0,4) u(1,3) 5 6
//! tolerance abs=1e-5
float4 main(float4 at : SV_Position, float2 p : TEXCOORD0, float4 q : TEXCOORD1) : SV_Target {
    return float4(ddx(p.x), ddy(p.y), fwidth(p.x + p.y), ddx(q.y) + q.z);
}
