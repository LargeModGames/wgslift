//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
//! reference d3d11
// An index can follow a swizzle on the left side. DXC loses the write.
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float4 v = p;
    v.zy[0] += 1;
    v.xw[1] = 9;
    return v;
}
