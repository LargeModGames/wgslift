//! pixel 16x16
float4 main(float4 pos : SV_Position) : SV_Target {
    float r = 0;
    for (int i = 0; i < 6; i++) {
        switch (int(pos.x) % 6 - 1) {
            case -1: r += 1; break;
            case 0:
            case 1: r += 10; break;
            case 2: { if (pos.y > 8) break; r += 100; break; }
            case 3: return float4(r, i, 3, 3);
            default: r += 1000; break;
        }
        if (r > 2000) break;
    }
    return float4(r, 0, 0, 1);
}
