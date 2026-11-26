//! Composites the SDR scene and premultiplied UI planes submitted to PresentX.

use super::*;
use std::sync::Arc;
use windows::core::{Result, s};

pub(crate) struct Surface {
    pub(crate) image: Arc<crate::resource::HostTexture>,
    pub(crate) source: Option<[i32; 4]>,
    pub(crate) placement: [f32; 4],
}

/// Whether spatial presentation of the game's linear HDR render target is enabled.
pub(crate) fn spatial_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("VICTORY_SPATIAL_SCENE_PS")
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .is_some_and(|s| !s.is_empty() && s != "0" && s != "off")
    })
}

/// Optional explicit producer shader hashes for spatial HDR presentation.
/// Select the producer by shader identity, since resources rotate and alias.
pub(crate) fn spatial_source() -> Option<&'static [String]> {
    static SOURCE: std::sync::OnceLock<Option<Vec<String>>> = std::sync::OnceLock::new();
    SOURCE.get_or_init(|| {
        if !spatial_enabled() {
            return None;
        }
        let setting = std::env::var("VICTORY_SPATIAL_SCENE_PS").ok()?;
        let sources: Vec<_> = setting.split(',').map(str::trim)
            .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_ascii_lowercase).collect();
        Some(sources)
    }).as_deref()
}

/// Fallback detection for camera cuts that render the sub-1080p RGBA16F scene
/// with a pixel shader variant outside the explicit list.
pub(crate) fn spatial_auto() -> bool {
    static AUTO: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AUTO.get_or_init(|| {
        spatial_enabled()
            && std::env::var_os("VICTORY_SPATIAL_SCENE_AUTO").is_none_or(|v| v != "0")
    })
}

fn hold_frames() -> u64 {
    static HOLD: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *HOLD.get_or_init(|| {
        std::env::var("VICTORY_SPATIAL_HOLD_FRAMES")
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(90)
    })
}

fn auto_exposure_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_AUTO_EXPOSURE").is_none_or(|v| v != "0"))
}

fn exposure_params() -> [f32; 4] {
    static PARAMS: std::sync::OnceLock<[f32; 4]> = std::sync::OnceLock::new();
    *PARAMS.get_or_init(|| {
        let bias = std::env::var("VICTORY_EXPOSURE_BIAS")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        let mut min_scale = 0.02_f32;
        let mut max_scale = 32.0_f32;
        if let Ok(limits) = std::env::var("VICTORY_EXPOSURE_LIMITS") {
            let parsed: Vec<f32> = limits
                .split(',')
                .filter_map(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
                .collect();
            if let [lo, hi, ..] = parsed[..]
                && lo <= hi
            {
                min_scale = lo;
                max_scale = hi;
            }
        }
        let rate = std::env::var("VICTORY_EXPOSURE_RATE")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1.0)
            .unwrap_or(0.18);
        [bias, min_scale, max_scale, rate]
    })
}

fn use_reinhard() -> bool {
    static REINHARD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *REINHARD.get_or_init(|| {
        std::env::var("VICTORY_TONEMAP")
            .ok()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("reinhard"))
    })
}

fn sharpen_strength() -> f32 {
    static STRENGTH: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *STRENGTH.get_or_init(|| match std::env::var("VICTORY_SHARPEN") {
        Ok(s) => {
            let trimmed = s.trim();
            if trimmed.eq_ignore_ascii_case("off") {
                0.0
            } else {
                trimmed
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.6)
                    .clamp(0.0, 1.0)
            }
        }
        Err(_) => 0.6,
    })
}

#[derive(Clone)]
pub(crate) struct SceneCandidate {
    pub(crate) image: Arc<crate::resource::HostTexture>,
    pub(crate) source: Option<[i32; 4]>,
    pub(crate) explicit: bool,
}

#[derive(Clone)]
pub(super) struct SceneFrame {
    pub(super) frame: u64,
    pub(super) image: Arc<crate::resource::HostTexture>,
    pub(super) source: Option<[i32; 4]>,
}

static SCENE: std::sync::Mutex<Option<SceneFrame>> = std::sync::Mutex::new(None);

pub(super) fn publish_scene(scene: SceneFrame) {
    let mut latest = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    if latest.as_ref().is_none_or(|prev| prev.frame <= scene.frame) {
        *latest = Some(scene);
    }
}

fn take_scene(frame: u64) -> Option<Surface> {
    let mut current = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(feature = "diagnostics")]
    if crate::capture::target_frame(frame) {
        tracing::info!(frame, rendered = ?current.as_ref().map(|s| s.frame), "spatial scene at presentation");
    }
    let scene = current.as_ref()?;
    // Allow 1-frame ahead skew when an async submission lands right around FRAMES++,
    // and hold the last valid 3D scene across UI-only 30 Hz PresentX ticks so
    // subtitles/cuts do not flash a black 1080p base buffer between world frames.
    if scene.frame > frame + 1 {
        return None;
    }
    let age = frame.saturating_sub(scene.frame);
    if age > hold_frames() {
        *current = None;
        return None;
    }
    Some(Surface {
        image: scene.image.clone(),
        source: scene.source,
        placement: [0., 0., 1., 1.],
    })
}

#[cfg(test)]
#[test]
fn compositor_compiles_with_the_runtime_hlsl_compiler() {
    compile(METER_SHADER, s!("main"), s!("cs_5_1")).expect("HDR auto-exposure metering");
    compile(SHADER, s!("main"), s!("cs_5_1")).expect("SDR and spatial HDR composition");
}

/// Scale the output and swap chain only. Plane rectangles remain in their own texel coordinates.
fn composition_size(width: u64, height: u32, cap: Option<u32>) -> (u64, u32) {
    match cap {
        Some(cap) if cap > 0 && cap < height => {
            let scaled = (width * u64::from(cap) + u64::from(height / 2)) / u64::from(height);
            (scaled.max(1), cap)
        }
        _ => (width, height),
    }
}

#[test]
fn output_cap_preserves_aspect_and_never_enlarges_a_plane() {
    assert_eq!(composition_size(1920, 1080, Some(720)), (1280, 720));
    assert_eq!(composition_size(2560, 1080, Some(720)), (1707, 720));
    assert_eq!(composition_size(1280, 720, Some(1080)), (1280, 720));
    assert_eq!(composition_size(1920, 1080, None), (1920, 1080));
}

impl Surface {
    fn coordinates(&self, width: u64, height: u32) -> [[f32; 4]; 2] {
        let [l, t, r, b] = self.source.unwrap_or([0, 0, width as i32, height as i32]);
        let (w, h) = (width as f32, height as f32);
        [
            [l as f32 / w, t as f32 / h, r as f32 / w, b as f32 / h],
            self.placement,
        ]
    }
}

const METER_SHADER: &str = r#"
Texture2D<float4> scene : register(t0);
RWBuffer<uint> exposure : register(u0);
SamplerState linearClamp : register(s0);
cbuffer MeterParams : register(b0) {
    float4 src0;
    float biasEv;
    float minScale;
    float maxScale;
    float adaptRate;
    uint autoOn;
}
groupshared float sharedLog[256];
groupshared float sharedWeight[256];
groupshared float sharedMax[256];

[RootSignature("DescriptorTable(SRV(t0),UAV(u0)),RootConstants(num32BitConstants=9,b0),StaticSampler(s0,filter=FILTER_MIN_MAG_MIP_LINEAR,addressU=TEXTURE_ADDRESS_CLAMP,addressV=TEXTURE_ADDRESS_CLAMP,addressW=TEXTURE_ADDRESS_CLAMP)")]
[numthreads(16,16,1)]
void main(uint3 tid : SV_GroupThreadID, uint idx : SV_GroupIndex) {
    float2 gridUv = (float2(tid.xy) + 0.5) / 16.0;
    float2 uv = lerp(src0.xy, src0.zw, gridUv);
    float3 raw = scene.SampleLevel(linearClamp, uv, 0).rgb;
    bool valid = all(raw >= 0.0) && all(raw < 65504.0);
    float3 c = valid ? raw : 0.0;
    float luma = dot(c, float3(0.2126, 0.7152, 0.0722));
    float2 centered = gridUv - 0.5;
    float weight = lerp(1.5, 0.5, saturate(dot(centered, centered) * 2.5));
    sharedLog[idx] = weight * log2(clamp(luma, 1e-4, 64.0));
    sharedWeight[idx] = weight;
    sharedMax[idx] = luma;
    GroupMemoryBarrierWithGroupSync();

    [unroll]
    for (uint s = 128u; s > 0u; s >>= 1u) {
        if (idx < s) {
            sharedLog[idx] += sharedLog[idx + s];
            sharedWeight[idx] += sharedWeight[idx + s];
            sharedMax[idx] = max(sharedMax[idx], sharedMax[idx + s]);
        }
        GroupMemoryBarrierWithGroupSync();
    }

    if (idx != 0u) return;
    float manual = clamp(exp2(biasEv), minScale, maxScale);
    if (autoOn == 0u) {
        exposure[0] = asuint(manual);
        return;
    }
    if (sharedMax[0] < 1e-5) {
        if (exposure[2] == 0u) {
            exposure[0] = asuint(manual);
        }
        return;
    }
    float avgLuma = exp2(sharedLog[0] / max(sharedWeight[0], 1e-4));
    float key = 0.18 * exp2(biasEv);
    float target = clamp(key / max(avgLuma, 1e-4), minScale, maxScale);
    float prev = (exposure[2] != 0u) ? asfloat(exposure[0]) : target;
    if (!(prev > 0.0 && prev < 65504.0)) prev = target;
    float diffStops = abs(log2(max(target, 1e-4) / max(prev, 1e-4)));
    float rate = (exposure[2] == 0u) ? 1.0 : ((diffStops > 2.5) ? max(adaptRate, 0.85) : adaptRate);
    float adapted = exp2(lerp(log2(max(prev, 1e-4)), log2(max(target, 1e-4)), saturate(rate)));
    exposure[0] = asuint(clamp(adapted, minScale, maxScale));
    exposure[1] = asuint(avgLuma);
    exposure[2] = 1u;
}
"#;

const SHADER: &str = r#"
Texture2D<float4> scene : register(t0);
Texture2D<float4> ui : register(t1);
Buffer<uint> exposure : register(t2);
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
[RootSignature("DescriptorTable(SRV(t0,numDescriptors=3),UAV(u0)),RootConstants(num32BitConstants=18,b0),StaticSampler(s0,filter=FILTER_MIN_MAG_MIP_LINEAR,addressU=TEXTURE_ADDRESS_CLAMP,addressV=TEXTURE_ADDRESS_CLAMP,addressW=TEXTURE_ADDRESS_CLAMP)")]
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
    }
    float4 over = plane(ui, uv, src1, dst1);
    screen[id.xy] = float4(over.rgb + baseRgb * (1-over.a), 1);
}
"#;

pub(super) struct Compositor {
    meter_root: ID3D12RootSignature,
    meter_pipeline: ID3D12PipelineState,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    exposure: ID3D12Resource,
    output: ID3D12Resource,
    list: HostList,
    size: (u64, u32),
}

impl Compositor {
    fn new(host: &Host, size: (u64, u32)) -> Result<Self> {
        let meter_code = compile(METER_SHADER, s!("main"), s!("cs_5_1"))?;
        let code = compile(SHADER, s!("main"), s!("cs_5_1"))?;
        let device = &host.device;
        // SAFETY: descriptions refer to live data through each creation.
        unsafe {
            let meter_root: ID3D12RootSignature = device.CreateRootSignature(0, &meter_code)?;
            let meter_pipeline =
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&meter_root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: meter_code.as_ptr().cast(),
                        BytecodeLength: meter_code.len(),
                    },
                    ..Default::default()
                })?;
            let root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
            let pipeline =
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })?;
            let views = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 6,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            let default_heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                CreationNodeMask: 1,
                VisibleNodeMask: 1,
                ..Default::default()
            };
            let mut exposure = None;
            device.CreateCommittedResource(
                &default_heap,
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: 16,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_UNKNOWN,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut exposure,
            )?;
            let mut output = None;
            device.CreateCommittedResource(
                &default_heap,
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: size.0,
                    Height: size.1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut output,
            )?;
            let list = host.new_list()?;
            list.close();
            Ok(Self {
                meter_root,
                meter_pipeline,
                root,
                pipeline,
                views,
                exposure: exposure.unwrap(),
                output: output.unwrap(),
                list,
                size,
            })
        }
    }

    fn compose(&self, host: &Host, planes: [&Surface; 2], linear_scene: bool) {
        self.compose_with_sharpness(host, planes, linear_scene, sharpen_strength());
    }

    fn compose_with_sharpness(
        &self,
        host: &Host,
        planes: [&Surface; 2],
        linear_scene: bool,
        sharpness: f32,
    ) {
        // SAFETY: execute waits for the previous use of the descriptors and command list.
        unsafe {
            self.list.reset();
            let list = &self.list.list;
            let cpu_base = self.views.GetCPUDescriptorHandleForHeapStart();
            let gpu_base = self.views.GetGPUDescriptorHandleForHeapStart();
            let stride = host
                .device
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
                as usize;
            let cpu_at = |idx: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu_base.ptr + idx * stride };
            let gpu_at = |idx: usize| D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu_base.ptr + (idx * stride) as u64 };
            let mut constants = [[[0.; 4]; 2]; 2];
            let mut restore = Vec::with_capacity(3);
            for (i, plane) in planes.into_iter().enumerate() {
                let tex = &plane.image.texture;
                let desc = tex.GetDesc();
                constants[i] = plane.coordinates(desc.Width, desc.Height);
                let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: if linear_scene && i == 0 { DXGI_FORMAT_R16G16B16A16_FLOAT } else { DXGI_FORMAT_R8G8B8A8_UNORM },
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D12_TEX2D_SRV {
                            MipLevels: 1,
                            ..Default::default()
                        },
                    },
                };
                host.device.CreateShaderResourceView(tex, Some(&view), cpu_at(2 + i));
                if i == 0 && linear_scene {
                    host.device.CreateShaderResourceView(tex, Some(&view), cpu_at(0));
                }
                let before =
                    D3D12_RESOURCE_STATES(plane.image.state.load(Ordering::Relaxed) as i32);
                let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
                if !before.contains(read) && (i == 0 || tex != &planes[0].image.texture) {
                    list.ResourceBarrier(&[transition(tex, before, read)]);
                    restore.push(transition(tex, read, before));
                }
            }
            let exp_uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_UINT,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV {
                        NumElements: 4,
                        ..Default::default()
                    },
                },
            };
            let exp_srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_UINT,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_SRV {
                        NumElements: 4,
                        ..Default::default()
                    },
                },
            };
            host.device.CreateUnorderedAccessView(&self.exposure, None, Some(&exp_uav), cpu_at(1));
            host.device.CreateShaderResourceView(&self.exposure, Some(&exp_srv), cpu_at(4));
            host.device.CreateUnorderedAccessView(&self.output, None, None, cpu_at(5));

            let common = D3D12_RESOURCE_STATE_COMMON;
            let uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
            let srv = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
            list.SetDescriptorHeaps(&[Some(self.views.clone())]);

            if linear_scene {
                let [bias, min_s, max_s, rate] = exposure_params();
                let src0 = constants[0][0];
                let meter_consts: [u32; 9] = [
                    src0[0].to_bits(),
                    src0[1].to_bits(),
                    src0[2].to_bits(),
                    src0[3].to_bits(),
                    bias.to_bits(),
                    min_s.to_bits(),
                    max_s.to_bits(),
                    rate.to_bits(),
                    u32::from(auto_exposure_enabled()),
                ];
                list.ResourceBarrier(&[transition(&self.exposure, common, uav)]);
                list.SetComputeRootSignature(&self.meter_root);
                list.SetPipelineState(&self.meter_pipeline);
                list.SetComputeRootDescriptorTable(0, gpu_at(0));
                list.SetComputeRoot32BitConstants(1, 9, meter_consts.as_ptr().cast(), 0);
                list.Dispatch(1, 1, 1);
                list.ResourceBarrier(&[
                    D3D12_RESOURCE_BARRIER {
                        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                        Anonymous: D3D12_RESOURCE_BARRIER_0 {
                            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                                pResource: std::mem::transmute_copy(&self.exposure),
                            }),
                        },
                        ..Default::default()
                    },
                    transition(&self.exposure, uav, srv),
                ]);
            } else {
                list.ResourceBarrier(&[transition(&self.exposure, common, srv)]);
            }

            let flags = u32::from(linear_scene) | (u32::from(use_reinhard()) << 1);
            list.ResourceBarrier(&[transition(&self.output, common, uav)]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRootDescriptorTable(0, gpu_at(2));
            list.SetComputeRoot32BitConstants(1, 16, constants.as_ptr().cast(), 0);
            list.SetComputeRoot32BitConstant(1, flags, 16);
            list.SetComputeRoot32BitConstant(1, sharpness.to_bits(), 17);
            list.Dispatch((self.size.0 as u32).div_ceil(8), self.size.1.div_ceil(8), 1);
            restore.push(transition(&self.exposure, srv, common));
            restore.push(transition(&self.output, uav, common));
            list.ResourceBarrier(&restore);
            self.list.close();
            host.execute(&[&self.list]);
        }
    }
}

impl Host {
    pub(crate) fn present_pair(
        &self,
        base: &Surface,
        overlay: &Surface,
        frame: u64,
    ) -> Result<Option<bool>> {
        // SAFETY: both input resources are held for the duration of composition.
        let [a, b] = unsafe {
            [
                base.image.texture.GetDesc(),
                overlay.image.texture.GetDesc(),
            ]
        };
        if [a, b].iter().any(|d| {
            !matches!(d.Format.0, 27 | 28)
                || d.SampleDesc.Count != 1
                || d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
                || d.DepthOrArraySize != 1
                || d.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
        }) {
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                crate::object::E_NOTIMPL,
            )));
        }
        static CAP: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
        let cap = CAP.get_or_init(|| std::env::var("VICTORY_COMPOSE_HEIGHT").ok()?.trim().parse().ok());
        let size = composition_size(a.Width, a.Height, *cap);
        let mut state = self.compositor.lock().unwrap_or_else(|e| e.into_inner());
        if state.as_ref().is_none_or(|c| c.size != size) {
            settle_now(WHY_SYNC);
            *state = Some(Compositor::new(self, size)?);
        }
        let compositor = state.as_ref().unwrap();
        let spatial = spatial_enabled().then(|| take_scene(frame)).flatten();
        if let Some(scene) = &spatial {
            static FIRST: std::sync::Once = std::sync::Once::new();
            FIRST.call_once(|| {
                // SAFETY: the chosen scene owns its resource.
                let source = unsafe { scene.image.texture.GetDesc() };
                tracing::info!(frame, source_width = source.Width, source_height = source.Height,
                    output_width = size.0, output_height = size.1,
                    primary_width = a.Width, primary_height = a.Height,
                    ui_width = b.Width, ui_height = b.Height,
                    "presenting the rendered HDR scene with spatial scaling");
            });
        }
        compositor.compose(self, [spatial.as_ref().unwrap_or(base), overlay], spatial.is_some());
        Ok(self.present(
            &compositor.output,
            D3D12_RESOURCE_STATE_COMMON.0 as u32,
            frame,
        ))
    }
}

#[cfg(test)]
mod auto_exposure_tests {
    use super::*;

    fn f32_to_f16(v: f32) -> u16 {
        let b = v.to_bits();
        let sign = ((b >> 16) & 0x8000) as u16;
        let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
        let mant = b & 0x007f_ffff;
        if exp <= 0 {
            return sign;
        }
        if exp >= 31 {
            return sign | 0x7c00;
        }
        sign | ((exp as u16) << 10) | ((mant >> 13) as u16)
    }

    #[test]
    fn dark_hdr_scene_is_lifted_and_bright_sky_rolls_off_on_gpu() {
        let Some(host) = crate::host::host() else {
            return;
        };
        let compositor = Compositor::new(host, (16, 16)).expect("compositor");
        let make_tex = |format: DXGI_FORMAT| -> Arc<crate::resource::HostTexture> {
            let mut tex: Option<ID3D12Resource> = None;
            // SAFETY: valid 16x16 texture descriptor.
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_DEFAULT,
                            CreationNodeMask: 1,
                            VisibleNodeMask: 1,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                            Width: 16,
                            Height: 16,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            Format: format,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            ..Default::default()
                        },
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut tex,
                    )
                    .unwrap();
            }
            Arc::new(crate::resource::HostTexture::new(
                tex.unwrap(),
                D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
            ))
        };

        let hdr = make_tex(DXGI_FORMAT_R16G16B16A16_FLOAT);
        let ui = make_tex(DXGI_FORMAT_R8G8B8A8_UNORM);
        let (upload, upload_ptr) = host.upload_buffer(16 * 256).unwrap();
        let readback: ID3D12Resource = {
            let mut rb: Option<ID3D12Resource> = None;
            // SAFETY: valid readback buffer.
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_READBACK,
                            CreationNodeMask: 1,
                            VisibleNodeMask: 1,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                            Width: 16 * 256,
                            Height: 1,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            Format: DXGI_FORMAT_UNKNOWN,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                            ..Default::default()
                        },
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut rb,
                    )
                    .unwrap();
            }
            rb.unwrap()
        };

        // Initialize UI plane to transparent zeros.
        unsafe {
            std::ptr::write_bytes(upload_ptr, 0, 16 * 256);
            let list = host.new_list().unwrap();
            let dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&ui.texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&upload),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                            Width: 16,
                            Height: 16,
                            Depth: 1,
                            RowPitch: 256,
                        },
                    },
                },
            };
            list.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
            list.list.ResourceBarrier(&[transition(
                &ui.texture,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COMMON,
            )]);
            list.close();
            host.execute(&[&list]);
            ui.state.store(D3D12_RESOURCE_STATE_COMMON.0 as u32, Ordering::Relaxed);
        }

        let eval_radiance = |radiance: f32| -> u8 {
            let half = f32_to_f16(radiance);
            let one = f32_to_f16(1.0);
            unsafe {
                for y in 0..16usize {
                    let row = upload_ptr.add(y * 256).cast::<u16>();
                    for x in 0..16usize {
                        *row.add(x * 4) = half;
                        *row.add(x * 4 + 1) = half;
                        *row.add(x * 4 + 2) = half;
                        *row.add(x * 4 + 3) = one;
                    }
                }
                let list = host.new_list().unwrap();
                let prev = D3D12_RESOURCE_STATES(hdr.state.load(Ordering::Relaxed) as i32);
                if prev != D3D12_RESOURCE_STATE_COPY_DEST {
                    list.list.ResourceBarrier(&[transition(&hdr.texture, prev, D3D12_RESOURCE_STATE_COPY_DEST)]);
                }
                let dst = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&hdr.texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                let src = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&upload),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                                Width: 16,
                                Height: 16,
                                Depth: 1,
                                RowPitch: 256,
                            },
                        },
                    },
                };
                list.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
                list.list.ResourceBarrier(&[transition(
                    &hdr.texture,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COMMON,
                )]);
                list.close();
                host.execute(&[&list]);
                hdr.state.store(D3D12_RESOURCE_STATE_COMMON.0 as u32, Ordering::Relaxed);
            }
            let s0 = Surface { image: hdr.clone(), source: None, placement: [0., 0., 1., 1.] };
            let s1 = Surface { image: ui.clone(), source: None, placement: [0., 0., 1., 1.] };
            compositor.compose(host, [&s0, &s1], true);

            unsafe {
                let list = host.new_list().unwrap();
                list.list.ResourceBarrier(&[transition(
                    &compositor.output,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                let src = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&compositor.output),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                let dst = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&readback),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                                Width: 16,
                                Height: 16,
                                Depth: 1,
                                RowPitch: 256,
                            },
                        },
                    },
                };
                list.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
                list.list.ResourceBarrier(&[transition(
                    &compositor.output,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_COMMON,
                )]);
                list.close();
                host.execute(&[&list]);
                let mut ptr = std::ptr::null_mut();
                readback.Map(0, None, Some(&mut ptr)).unwrap();
                let val = *ptr.cast::<u8>();
                readback.Unmap(0, None);
                val
            }
        };

        // 1) Night radiance (-5.5 EV ~ 0.005): without auto-exposure this was 14/255 (~black);
        //    with GPU auto-exposure + ACES it lifts into clear midtones (> 85/255).
        let night = eval_radiance(0.005);
        assert!(night >= 85 && night <= 160, "expected dark night scene to lift into midtones, got {night}");

        // 2) Sudden cut to bright daylight (8.0 radiance): scene-cut snap + ACES roll-off keeps
        //    detail below hard clip (< 245/255) after adaptation settles.
        let _ = eval_radiance(8.0);
        let day = eval_radiance(8.0);
        assert!(day >= 120 && day < 245, "expected bright scene to roll off without clipping, got {day}");

        // 3) 2x upscale (16x16 -> 32x32, matching 540p -> 1080p): CAS increases midtone edge
        //    transition slope without ringing past [0, 255].
        let upscaler = Compositor::new(host, (32, 32)).expect("32x32 compositor");
        let rb32: ID3D12Resource = {
            let mut rb: Option<ID3D12Resource> = None;
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_READBACK,
                            CreationNodeMask: 1,
                            VisibleNodeMask: 1,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                            Width: 32 * 256,
                            Height: 1,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            Format: DXGI_FORMAT_UNKNOWN,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                            ..Default::default()
                        },
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut rb,
                    )
                    .unwrap();
            }
            rb.unwrap()
        };
        unsafe {
            let one = f32_to_f16(1.0);
            for y in 0..16usize {
                let row = upload_ptr.add(y * 256).cast::<u16>();
                for x in 0..16usize {
                    let r = match x {
                        0..=6 => 0.08,
                        7 => 0.11,
                        8 => 0.15,
                        _ => 0.18,
                    };
                    let half = f32_to_f16(r);
                    *row.add(x * 4) = half;
                    *row.add(x * 4 + 1) = half;
                    *row.add(x * 4 + 2) = half;
                    *row.add(x * 4 + 3) = one;
                }
            }
            let list = host.new_list().unwrap();
            let prev = D3D12_RESOURCE_STATES(hdr.state.load(Ordering::Relaxed) as i32);
            if prev != D3D12_RESOURCE_STATE_COPY_DEST {
                list.list.ResourceBarrier(&[transition(&hdr.texture, prev, D3D12_RESOURCE_STATE_COPY_DEST)]);
            }
            let dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&hdr.texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&upload),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                            Width: 16,
                            Height: 16,
                            Depth: 1,
                            RowPitch: 256,
                        },
                    },
                },
            };
            list.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
            list.list.ResourceBarrier(&[transition(
                &hdr.texture,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COMMON,
            )]);
            list.close();
            host.execute(&[&list]);
            hdr.state.store(D3D12_RESOURCE_STATE_COMMON.0 as u32, Ordering::Relaxed);
        }
        let sample_row = |sharp: f32| -> [u8; 32] {
            let s0 = Surface { image: hdr.clone(), source: None, placement: [0., 0., 1., 1.] };
            let s1 = Surface { image: ui.clone(), source: None, placement: [0., 0., 1., 1.] };
            upscaler.compose_with_sharpness(host, [&s0, &s1], true, sharp);
            unsafe {
                let list = host.new_list().unwrap();
                list.list.ResourceBarrier(&[transition(
                    &upscaler.output,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                let src = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&upscaler.output),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                let dst = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&rb32),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                                Width: 32,
                                Height: 32,
                                Depth: 1,
                                RowPitch: 256,
                            },
                        },
                    },
                };
                list.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
                list.list.ResourceBarrier(&[transition(
                    &upscaler.output,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_COMMON,
                )]);
                list.close();
                host.execute(&[&list]);
                let mut ptr = std::ptr::null_mut();
                rb32.Map(0, None, Some(&mut ptr)).unwrap();
                let mut out = [0u8; 32];
                let row = ptr.cast::<u8>().add(16 * 256);
                for (x, dst_px) in out.iter_mut().enumerate() {
                    *dst_px = *row.add(x * 4);
                }
                rb32.Unmap(0, None);
                out
            }
        };
        let _ = sample_row(0.0); // settle exposure on the step image
        let unsharp = sample_row(0.0);
        let sharp = sample_row(0.6);
        let unsharp_edge = i32::from(unsharp[17]) - i32::from(unsharp[14]);
        let sharp_edge = i32::from(sharp[17]) - i32::from(sharp[14]);
        assert!(
            sharp_edge > unsharp_edge,
            "expected CAS upscale to increase edge contrast across transition: unsharp={unsharp_edge} ({:?}) vs sharp={sharp_edge} ({:?})",
            &unsharp[12..20],
            &sharp[12..20]
        );
        assert_eq!(sharp[2], unsharp[2], "flat region must stay unchanged under CAS");
        assert_eq!(sharp[29], unsharp[29], "flat region must stay unchanged under CAS");
    }
}
