//! pixel 16x16
//! input TEXCOORD0: u(0,8) v(0,8)
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float sum = 0;
    int skipped = 0;
    [loop] for (int i = 0; i < 10; i++) {
        if (i > p.x) break;
        if (i == 3) { skipped++; continue; }
        for (int j = 0; j < 2; ++j) sum += j * p.y;
        sum += i;
    }
    int n = 0;
    while (n < 6) n += 2;
    do { --n; } while (n > 3);
    return float4(sum, skipped, n, 0);
}
