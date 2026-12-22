// Atomic counters in a byte address buffer.
struct Particle
{
    float3 position;
    float  mass;
    uint   material;
};

StructuredBuffer<Particle> particles : register(t0);
// One count for each of 8 bins.
RWByteAddressBuffer histogram : register(u0);
// The largest mass, in 1/1000, and its bin.
RWStructuredBuffer<uint2> heaviest : register(u1);

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint count, stride;
    particles.GetDimensions(count, stride);
    if (id.x >= count)
        return;

    Particle particle = particles[id.x];
    uint bin = min(uint(particle.mass * 8), 7);
    histogram.InterlockedAdd(bin * 4, 1);

    uint before;
    uint mass = uint(particle.mass * 1000);
    InterlockedMax(heaviest[0].x, mass, before);
    if (mass > before)
        InterlockedMax(heaviest[0].y, bin);
}
