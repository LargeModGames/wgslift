//! # A float3 in a structured buffer takes 12 bytes, without padding.
//! compute 1
//! buffer particles: {float3, float, uint, float2}[32] = random(3,0,8)
//! output moved: {float3, float, uint, float2}[32] = 0
//! tolerance abs=1e-6
struct Particle { float3 position; float mass; uint id; float2 speed; };
StructuredBuffer<Particle> particles;
RWStructuredBuffer<Particle> moved;
[numthreads(32, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    Particle p = particles[i];
    p.position.xz += p.speed;
    p.mass = -p.mass;
    p.id = p.id * 2 + i;
    p.speed = p.speed.yx;
    moved[i] = p;
}
