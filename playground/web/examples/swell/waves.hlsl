// The waves as a spectrum: how high the wave of each length and direction is, and where it
// is now. From J. Tessendorf, "Simulating ocean water", with the spectrum that the JONSWAP
// project measured in the North Sea.
#include "common.hlsli"

RWTexture2DArray<float4> result : register(u0);

struct Jonswap
{
    float speed, peak, alpha;

    float energy(float omega)
    {
        float ratio = peak / omega;
        float width = omega < peak ? 0.07 : 0.09;
        float off = (omega - peak) / (width * peak);
        return alpha * Gravity * Gravity / pow(omega, 5) * exp(-1.25 * pow(ratio, 4))
            * pow(3.3, exp(-0.5 * off * off));
    }

    // How much of it goes in a direction. `angle` is measured from the wind.
    float spread(float omega, float angle)
    {
        float ratio = omega / peak;
        float s = ratio < 1 ? 6.97 * pow(ratio, 4.06) : 9.77 * pow(ratio, -2.5);
        s += 16 * tanh(1 / ratio) * swell * swell;
        return 0.2821 * sqrt(s + 0.25) * pow(abs(cos(0.5 * angle)), 2 * s);
    }
};

Jonswap sea()
{
    Jonswap s;
    float metres = fetch * 1000;
    s.speed = wind;
    s.peak = 22 * pow(Gravity * Gravity / (wind * metres), 1 / 3.0);
    s.alpha = 0.076 * pow(wind * wind / (metres * Gravity), 0.22);
    return s;
}

// Two random numbers with a normal distribution, always the same for a wave.
float2 normal(int2 n, uint piece)
{
    uint3 v = uint3(n + SIZE, piece) * 1664525u + 1013904223u;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    v ^= v >> 16;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    float2 random = ((v.xy >> 8) + 0.5) * exp2(-24);
    float2 turn;
    sincos(Tau * random.y, turn.x, turn.y);
    return sqrt(-2 * log(random.x)) * turn;
}

// The wave `n` at the time 0, as a complex number.
float2 waveOf(int2 n, uint piece)
{
    static const float2 Wind = normalize(float2(0.36, -1));
    float cell = Tau / Side[piece];
    float2 k = n * cell;
    float number = length(k);
    if (number < Edges[piece] || number >= Edges[piece + 1])
        return 0;
    float omega = sqrt(Gravity * number);
    float angle = atan2(k.x * Wind.y - k.y * Wind.x, dot(k, Wind));
    Jonswap s = sea();
    float energy = s.energy(omega) * s.spread(omega, angle) * 0.5 * Gravity / (omega * number);
    return 0.5 * cell * sqrt(energy) * normal(n, piece);
}

float2 multiply(float2 a, float2 b) { return float2(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x); }

// The values of the sea are real numbers, so one complex transform can carry two of them.
float2 both(float2 a, float2 b) { return a + float2(-b.y, b.x); }

[numthreads(8, 8, 1)]
void Spectrum(uint3 id : SV_DispatchThreadID)
{
    uint piece = id.z / 2;
    int2 n = select(id.xy < SIZE / 2, (int2)id.xy, (int2)id.xy - SIZE);
    float2 k = n * Tau / Side[piece];
    float number = max(length(k), 1e-6);

    float2 turn;
    sincos(-sqrt(Gravity * number) * time, turn.y, turn.x);
    float2 height = multiply(waveOf(n, piece), turn)
        + multiply(waveOf(-n, piece) * float2(1, -1), turn * float2(1, -1));
    float2 ahead = float2(-height.y, height.x);  // a quarter of a wave before it

    // Water moves in circles: x and z of this movement, the height, and what they change
    // from place to place.
    if (id.z % 2 == 0)
        result[id] = float4(both(k.x / number * ahead, k.y / number * ahead), both(height, -k.x * k.y / number * height));
    else
        result[id] = float4(both(k.x * ahead, k.y * ahead), both(-k.x * k.x / number * height, -k.y * k.y / number * height));
}
