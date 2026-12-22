//! dialect d3d9
//! pixel 8x8 targets=2
struct Out { float4 a : COLOR0; float4 b : COLOR1; };
Out main(float2 p : TEXCOORD0) {
    Out o;
    o.a = float4(p, 0, 1);
    o.b = float4(p.yx * 2, 1, 0);
    return o;
}
