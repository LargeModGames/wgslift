@group(0) @binding(0) var<storage, read> source: array<u32>;
@group(0) @binding(1) var<storage, read_write> totals: array<atomic<u32>, 4>;
@group(0) @binding(2) var<storage, read_write> sums: array<u32>;
var<workgroup> local: array<u32, 64>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) index: u32) {
    let v = source[id.x];
    atomicAdd(&totals[0], v);
    atomicMax(&totals[1], v);
    atomicOr(&totals[2], v & 0x01010101u);
    atomicXor(&totals[3], v);
    local[index] = v;
    workgroupBarrier();
    sums[id.x] = local[63u - index] + local[index];
}
