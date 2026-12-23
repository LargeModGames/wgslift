//! dialect d3d9
//! pixel 16x16
//! uniform c: float4 = 1 2 3 4
float4 c;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float4 v = c.wzyx;
    v.yw = p;
    v.zx *= v.xz;
    v.rgb = v.bgr + p.xxy;
    float3 t = v.xxx;
    t.zy = c.rg;
    return float4(t.zyx, v.w).yzwx + v;
}
