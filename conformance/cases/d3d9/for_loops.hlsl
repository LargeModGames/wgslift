//! dialect d3d9
//! pixel 16x16
//! input TEXCOORD0: u(0,8) v(0,8)
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float sum = 0;
    float skipped = 0;
    for (int i = 0; i < 10; i++) {
        if (i > p.x) break;
        if (i == 3) { skipped += 1; continue; }
        sum += i * p.y;
    }
    int n = 0;
    while (n < 6) { n += 2; }
    do { n -= 1; } while (n > 3);
    return float4(sum, skipped, n, i);
}
