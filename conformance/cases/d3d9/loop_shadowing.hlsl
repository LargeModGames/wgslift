//! dialect d3d9
//! # The variable of the inner loop stays the current `i` after that loop.
//! pixel 16x16
//! fxc legacy
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float sum = 0;
    for (int i = 0; i < 4; i++) {
        for (int i = 0; i < 2; ++i) sum += i * p.y;
        sum += i;
    }
    return float4(sum, p, i);
}
