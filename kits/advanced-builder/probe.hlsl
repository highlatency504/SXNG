RaytracingAccelerationStructure scene : register(t0);
RWByteAddressBuffer results : register(u0);

[RootSignature("SRV(t0), UAV(u0)")]
[numthreads(8, 8, 1)]
void main(uint3 thread : SV_DispatchThreadID)
{
    RayDesc ray;
    ray.Origin = float3((thread.x + 0.25f) / 8.0f, (thread.y + 0.5f) / 8.0f, 1.0f);
    ray.Direction = float3(0.0f, 0.0f, -1.0f);
    ray.TMin = 0.0f;
    ray.TMax = 4.0f;
    RayQuery<RAY_FLAG_NONE> query;
    query.TraceRayInline(scene, RAY_FLAG_FORCE_OPAQUE, 0xff, ray);
    uint2 result = uint2(0, 0);
    while (query.Proceed())
    {
        if (query.CandidateType() == CANDIDATE_PROCEDURAL_PRIMITIVE)
        {
            bool inside = ray.Origin.x < 0.5f;
            if (inside)
            {
                query.CommitProceduralPrimitiveHit(1.0f);
            }
        }
    }
    if (query.CommittedStatus() == COMMITTED_TRIANGLE_HIT)
    {
        result = uint2(1 + query.CommittedPrimitiveIndex(), asuint(query.CommittedRayT()));
    }
    if (query.CommittedStatus() == COMMITTED_PROCEDURAL_PRIMITIVE_HIT)
    {
        result = uint2(16, asuint(query.CommittedRayT()));
    }
    results.Store2((thread.y * 8 + thread.x) * 8, result);
}
