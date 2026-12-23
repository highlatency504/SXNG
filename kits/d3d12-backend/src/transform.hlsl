RWByteAddressBuffer words : register(u0);

[RootSignature("UAV(u0)")]
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint address = id.x * 4;
    uint value = words.Load(address);
    words.Store(address, (value ^ 0xa53c8127u) * 17u + id.x);
}
