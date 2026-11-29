Texture2D<float4> scene : register(t0);
Texture2D<float4> ui : register(t1);
Buffer<uint> exposure : register(t2);
Texture2D<float4> surfaceColor : register(t3);
Texture2D<float> surfaceDepth : register(t4);
Texture2D<float4> surfaceNormal : register(t5);
RWTexture2D<float4> screen : register(u0);
SamplerState linearClamp : register(s0);
cbuffer Layout : register(b0) { float4 src0, dst0, src1, dst1; uint flags; float sharpness; }
float4 plane(Texture2D<float4> image, float2 uv, float4 src, float4 dst) {
    if (any(uv < dst.xy) || any(uv >= dst.zw)) return 0;
    return image.SampleLevel(linearClamp, lerp(src.xy, src.zw, (uv-dst.xy)/(dst.zw-dst.xy)), 0);
}
float3 aces_filmic(float3 x) {
    const float a = 2.51, b = 0.03, c = 2.43, d = 0.59, e = 0.14;
    return saturate((x * (a * x + b)) / (x * (c * x + d) + e));
}
float3 map_srgb(float3 raw, float scale, uint flags) {
    if ((flags & 1u) == 0u) return saturate(raw);
    float3 clean = (all(raw >= 0.0) && all(raw < 65504.0)) ? raw : 0.0;
    float3 radiance = clean * scale;
    float3 mapped = ((flags & 2u) != 0u) ? (radiance / (1.0 + radiance)) : aces_filmic(radiance);
    float3 hi = max(1.055 * pow(mapped, 1.0/2.4) - 0.055, 0.0);
    return lerp(12.92 * mapped, hi, step(0.0031308, mapped));
}
// Reconstruct a view-space normal from the nearest continuous depth differences.
// Reverse-Z ratios remove the near-plane scale; a discontinuity must not light the next surface.
float3 positionAt(int2 p, int2 size) {
    p = clamp(p, 0, size-1);
    float z = rcp(max(surfaceDepth.Load(int3(p,0)), 1e-7));
    float2 xy = (2.0*(float2(p)+0.5)-float2(size))/float(size.y);
    return float3(xy*float2(0.5,-0.5), 1.0)*z;
}
// Unpack two 12-bit octahedral normal coordinates stored in the G, B, A channels.
float3 materialNormal(int2 p) {
    uint3 bytes = (uint3)round(saturate(surfaceNormal.Load(int3(p,0)).gba) * 255.0);
    uint packed = bytes.x | (bytes.y << 8) | (bytes.z << 16);
    float2 xy = float2(packed & 4095u, packed >> 12) * (2.0 / 4095.0) - 1.0;
    float z = 1.0 - abs(xy.x) - abs(xy.y);
    xy += float2(xy.x >= 0 ? -1 : 1, xy.y >= 0 ? -1 : 1) * saturate(-z);
    return normalize(float3(xy,z));
}
float3 lightMaterial(float3 n, float3 color, float3 sceneHdr) {
    float sky = saturate(0.5 + 0.5 * n.z);
    float bounce = saturate(0.5 - 0.5 * n.z);
    float3 lightDir = normalize(float3(-0.38, -0.52, 0.76));
    float diffuse = saturate(dot(n, lightDir));
    float wrap = saturate((dot(n, lightDir) + 0.35) / 1.35);
    float3 hemi = lerp(float3(0.20, 0.17, 0.15), float3(0.42, 0.46, 0.54), sky)
        + bounce * float3(0.08, 0.065, 0.055);
    float3 sun = float3(0.72, 0.68, 0.63) * (0.65 * diffuse + 0.35 * wrap);
    float sceneLuma = dot(sceneHdr, float3(0.2126, 0.7152, 0.0722));
    float3 envTint = sceneHdr * smoothstep(0.08, 0.45, sceneLuma) * 0.45;
    float spec = pow(saturate(dot(n, normalize(lightDir + float3(0.0, 0.0, 1.0)))), 28.0);
    float3 lit = color * (hemi + sun + envTint) + 0.012 * spec;
    return map_srgb(lit, 1.0, flags);
}
float3 materialTap(int2 p, float3 background) {
    float z = surfaceDepth.Load(int3(p,0));
    if (!(z > 0.0 && z <= 1.0)) return background;
    float3 color = surfaceColor.Load(int3(p,0)).rgb;
    float weight = smoothstep(0.0002,0.0008,z);
    if ((flags & 64u) != 0u && z < 0.0008 && any(color > 0.0)
        && any(surfaceNormal.Load(int3(p,0)).gba > 0.0)) {
        // Reversed Z can be arbitrarily close to zero on distant geometry.
        // Matching material and packed-normal samples distinguish it from a cleared pixel.
        weight = 1.0;
    }
    if (weight == 0.0) return background;
    return lerp(background, lightMaterial(materialNormal(p), color, background), weight);
}
float3 opaqueLight(float2 uv, int2 size, float3 background) {
    if ((flags & 32u) != 0u) {
        // Resolve the covered samples after decoding each normal and shading its own material.
        // Interpolating packed octahedral bytes or sampling color across a silhouette loses detail.
        float2 texel = uv*size - 0.5;
        int2 p0 = int2(floor(texel));
        float2 f = frac(texel);
        float3 a = materialTap(clamp(p0,0,size-1),background);
        float3 b = materialTap(clamp(p0+int2(1,0),0,size-1),background);
        float3 c = materialTap(clamp(p0+int2(0,1),0,size-1),background);
        float3 d = materialTap(clamp(p0+1,0,size-1),background);
        return lerp(lerp(a,b,f.x),lerp(c,d,f.x),f.y);
    }
    int2 p = clamp(int2(uv*size), 0, size-1);
    float d = surfaceDepth.Load(int3(p,0));
    if (!(d > 0.0002 && d <= 1.0)) return background;
    if ((flags & 8u) != 0u) {
        float peak = max(background.r, max(background.g, background.b));
        float missing = (flags & 16u) != 0u ? 1.0 - smoothstep(0.035, 0.15, peak) : 1.0;
        if (missing <= 0.0) return background;
        float3 color = surfaceColor.SampleLevel(linearClamp,uv,0).rgb;
        return lerp(background, lightMaterial(materialNormal(p),color,background), missing * smoothstep(0.0002,0.0008,d));
    }
    float3 c = positionAt(p,size);
    float3 l = c-positionAt(p-int2(1,0),size), r = positionAt(p+int2(1,0),size)-c;
    float3 u = c-positionAt(p-int2(0,1),size), b = positionAt(p+int2(0,1),size)-c;
    float3 n = cross(abs(l.z)<abs(r.z)?l:r, abs(u.z)<abs(b.z)?u:b);
    if (dot(n,n) < 1e-14) return background;
    n = normalize(n);
    float3 lightDir = normalize(float3(-0.42,0.63,-0.66));
    float diffuse = saturate(dot(n, lightDir));
    float spec = pow(saturate(dot(n, normalize(lightDir-normalize(c)))), 12.0);
    float3 color = surfaceColor.SampleLevel(linearClamp, uv, 0).rgb;
    // A neutral dielectric reflection stays visible even on a dark diffuse material.
    float3 lit = color * (0.28 + 0.85*diffuse) + 0.04*(0.25+0.75*diffuse+3.0*spec);
    return lerp(background, map_srgb(lit, 1.0, flags), smoothstep(0.0002,0.0008,d));
}
[RootSignature("DescriptorTable(SRV(t0,numDescriptors=6),UAV(u0)),RootConstants(num32BitConstants=18,b0),StaticSampler(s0,filter=FILTER_MIN_MAG_MIP_LINEAR,addressU=TEXTURE_ADDRESS_CLAMP,addressV=TEXTURE_ADDRESS_CLAMP,addressW=TEXTURE_ADDRESS_CLAMP)")]
[numthreads(8,8,1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint w,h; screen.GetDimensions(w,h);
    if (id.x>=w || id.y>=h) return;
    float2 uv = (float2(id.xy)+0.5)/float2(w,h);
    float scale = 1.0;
    if ((flags & 1u) != 0u) {
        scale = asfloat(exposure[0]);
        if (!(scale > 0.0 && scale < 65504.0)) scale = 1.0;
    }
    float3 baseRgb = 0.0;
    if (all(uv >= dst0.xy) && all(uv < dst0.zw)) {
        uint sw, sh; scene.GetDimensions(sw, sh);
        float2 invSrc = 1.0 / max(float2(sw, sh), 1.0);
        float2 srcUv = lerp(src0.xy, src0.zw, (uv - dst0.xy) / (dst0.zw - dst0.xy));
        float3 e = map_srgb(scene.SampleLevel(linearClamp, srcUv, 0).rgb, scale, flags);
        float2 srcSpanPx = abs(src0.zw - src0.xy) * float2(sw, sh);
        float2 dstSpanPx = abs(dst0.zw - dst0.xy) * float2(w, h);
        if (sharpness > 0.001 && any(dstSpanPx > srcSpanPx * 1.05)) {
            float2 lo = min(src0.xy, src0.zw) + 0.5 * invSrc;
            float2 hi = max(src0.xy, src0.zw) - 0.5 * invSrc;
            float3 b = map_srgb(scene.SampleLevel(linearClamp, clamp(srcUv + float2(0.0, -invSrc.y), lo, hi), 0).rgb, scale, flags);
            float3 hTap = map_srgb(scene.SampleLevel(linearClamp, clamp(srcUv + float2(0.0, invSrc.y), lo, hi), 0).rgb, scale, flags);
            float3 d = map_srgb(scene.SampleLevel(linearClamp, clamp(srcUv + float2(-invSrc.x, 0.0), lo, hi), 0).rgb, scale, flags);
            float3 f = map_srgb(scene.SampleLevel(linearClamp, clamp(srcUv + float2(invSrc.x, 0.0), lo, hi), 0).rgb, scale, flags);
            float3 mnRGB = min(e, min(min(b, hTap), min(d, f)));
            float3 mxRGB = max(e, max(max(b, hTap), max(d, f)));
            float mnL = dot(mnRGB, float3(0.2126, 0.7152, 0.0722));
            float mxL = dot(mxRGB, float3(0.2126, 0.7152, 0.0722));
            float amp = sqrt(saturate(min(mnL, 1.0 - mxL) / max(mxL, 1e-5)));
            float peak = -rcp(lerp(8.0, 5.0, saturate(sharpness)));
            float wTap = amp * peak;
            baseRgb = saturate((e + (b + d + f + hTap) * wTap) * rcp(1.0 + 4.0 * wTap));
        } else {
            baseRgb = e;
        }
        if ((flags & 4u) != 0u) baseRgb = opaqueLight(srcUv, int2(sw,sh), baseRgb);
    }
    float4 over = plane(ui, uv, src1, dst1);
    screen[id.xy] = float4(over.rgb + baseRgb * (1-over.a), 1);
}
