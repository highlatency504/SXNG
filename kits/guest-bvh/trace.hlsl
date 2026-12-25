RaytracingAccelerationStructure scene : register(t0);
RWBuffer<uint> results : register(u0);

[numthreads(2, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    RayDesc ray;
    ray.Origin = id.x == 0 ? float3(0, 0, 0) : float3(3, 0, 0);
    ray.Direction = float3(0, 0, 1);
    ray.TMin = 0.1;
    ray.TMax = 4;
    RayQuery<RAY_FLAG_FORCE_OPAQUE> query;
    query.TraceRayInline(scene, RAY_FLAG_NONE, 0xff, ray);
    while (query.Proceed()) {}
    results[id.x] = query.CommittedStatus() == COMMITTED_TRIANGLE_HIT
        ? query.CommittedInstanceID() | (uint(round(query.CommittedRayT())) << 16)
        : 0xffffffff;
}
