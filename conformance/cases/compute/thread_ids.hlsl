//! compute 2 3 2
//! output ids: uint4[192] = 0
RWStructuredBuffer<uint4> ids;
[numthreads(4, 2, 2)]
void main(uint3 id : SV_DispatchThreadID, uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID,
          uint index : SV_GroupIndex) {
    uint at = id.x + id.y * 8 + id.z * 48;
    ids[at] = uint4(id.x | id.y << 8 | id.z << 16, group.x | group.y << 8 | group.z << 16,
                    local.x | local.y << 8 | local.z << 16, index);
}
