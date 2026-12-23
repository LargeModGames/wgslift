//! dialect d3d9
//! pixel 16x16
//! input TEXCOORD0: u(0,4) v(0,4)
static const float table[4] = { 0.5, -1, 2, 8 };
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float values[4];
    for (int i = 0; i < 4; i++) values[i] = table[3 - i] * p.y;
    int k = p.x;
    return float4(table[k], values[k], values[0], values[3]);
}
