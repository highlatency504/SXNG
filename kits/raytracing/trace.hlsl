#define ROOT "SRV(t0), SRV(t1), UAV(u0), RootConstants(num32BitConstants = 2, b0), SRV(t2)"

RaytracingAccelerationStructure scene : register(t0);
StructuredBuffer<float2> origins : register(t1);
RWStructuredBuffer<uint4> results : register(u0);

struct Box
{
    float3 low;
    float3 high;
};

StructuredBuffer<Box> boxes : register(t2);

cbuffer Rays : register(b0)
{
    uint count;
    uint mask;
};

[RootSignature(ROOT)]
[numthreads(64, 1, 1)]
void main(uint3 thread : SV_DispatchThreadID)
{
    uint index = thread.x;
    if (index >= count)
    {
        return;
    }
    RayDesc ray;
    ray.Origin = float3(origins[index], 0.0f);
    ray.Direction = float3(0.0f, 0.0f, 1.0f);
    ray.TMin = 0.001f;
    ray.TMax = 100.0f;
    RayQuery<RAY_FLAG_FORCE_OPAQUE> query;
    query.TraceRayInline(scene, RAY_FLAG_NONE, mask, ray);
    while (query.Proceed())
    {
    }
    uint4 identity = uint4(0, 0, 0, 0);
    uint4 position = uint4(0, 0, 0, 0);
    if (query.CommittedStatus() == COMMITTED_TRIANGLE_HIT)
    {
        float2 weights = query.CommittedTriangleBarycentrics();
        identity = uint4(1, query.CommittedInstanceID(), query.CommittedInstanceIndex(), query.CommittedPrimitiveIndex());
        position = uint4(query.CommittedGeometryIndex(), asuint(query.CommittedRayT()), asuint(weights.x), asuint(weights.y));
    }
    results[index * 2] = identity;
    results[index * 2 + 1] = position;
}

[RootSignature(ROOT)]
[numthreads(64, 1, 1)]
void boxes_main(uint3 thread : SV_DispatchThreadID)
{
    uint index = thread.x;
    if (index >= count)
    {
        return;
    }
    RayDesc ray;
    ray.Origin = float3(origins[index], 0.0f);
    ray.Direction = float3(0.0f, 0.0f, 1.0f);
    ray.TMin = 0.001f;
    ray.TMax = 100.0f;
    RayQuery<RAY_FLAG_NONE> query;
    query.TraceRayInline(scene, RAY_FLAG_NONE, mask, ray);
    while (query.Proceed())
    {
        if (query.CandidateType() == CANDIDATE_PROCEDURAL_PRIMITIVE)
        {
            Box box = boxes[query.CandidatePrimitiveIndex()];
            float3 origin = query.CandidateObjectRayOrigin();
            float3 direction = query.CandidateObjectRayDirection();
            float t = (box.low.z - origin.z) / direction.z;
            bool inside = all(origin.xy >= box.low.xy) && all(origin.xy <= box.high.xy);
            if (inside && t >= query.RayTMin() && t <= query.CommittedRayT())
            {
                query.CommitProceduralPrimitiveHit(t);
            }
        }
    }
    uint4 identity = uint4(0, 0, 0, 0);
    uint4 position = uint4(0, 0, 0, 0);
    if (query.CommittedStatus() == COMMITTED_PROCEDURAL_PRIMITIVE_HIT)
    {
        identity = uint4(2, query.CommittedInstanceID(), query.CommittedInstanceIndex(), query.CommittedPrimitiveIndex());
        position = uint4(query.CommittedGeometryIndex(), asuint(query.CommittedRayT()), 0, 0);
    }
    results[index * 2] = identity;
    results[index * 2 + 1] = position;
}
